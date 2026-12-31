# Memory and time of Pane next to Microsoft Edge, on the same live pages.
#   powershell -ExecutionPolicy Bypass -File tests\bench.ps1 -exe target\release\pane-browser.exe [-runs 3] [-part pages|tabs] [-site YouTube]
# Opens and closes windows and keeps them on top: leave them alone while it runs.
# A page that was measured while someone used the computer is measured again.
# Each browser has a profile of its own. Your own browser is not touched. Edge is kept from signing in with the Windows
# account, which would bring your favourites and extensions along.
# Memory: private working set of all processes of the browser together, 8 seconds after the page shows.
# Time: from starting the program until words or pictures are seen in the middle of the window.
# Each profile has seen the pages once before, so all browsers may use what they keep of them.
param([Parameter(Mandatory)][string]$exe, [int]$runs = 3, [string[]]$part = @('pages', 'tabs'), [string[]]$only = @('Pane', 'Pane, WebView2 only', 'Edge'), [string]$site = '', [string]$edge = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe")
$ErrorActionPreference = 'Stop'
$exe = (Resolve-Path $exe).Path
Add-Type -ReferencedAssemblies System.Drawing @'
using System; using System.Drawing; using System.Drawing.Imaging; using System.Runtime.InteropServices; using System.Text;
public static class See {
 [StructLayout(LayoutKind.Sequential)] struct R { public int l,t,r,b; } delegate bool P(IntPtr h, IntPtr l);
 [DllImport("user32.dll")] static extern bool EnumWindows(P p, IntPtr l); [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
 [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h); [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out R r);
 [DllImport("user32.dll")] static extern bool SetProcessDPIAware();
 [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int w, int g, uint f); [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetWindowTextW(IntPtr h, StringBuilder b, int n);
 static See(){ SetProcessDPIAware(); }
 [StructLayout(LayoutKind.Sequential)] struct L { public uint s,t; } [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref L l); [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
 public static uint Input(){ var l=new L(); l.s=8; GetLastInputInfo(ref l); return l.t; }
 public static IntPtr Window(int pid){ IntPtr f=IntPtr.Zero; EnumWindows((h,l)=>{ uint p; R r; GetWindowThreadProcessId(h,out p); if(p==pid&&IsWindowVisible(h)&&GetWindowRect(h,out r)&&r.r-r.l>300&&r.b-r.t>300){ f=h; return false; } return true; },IntPtr.Zero); return f; }
 public static void Size(IntPtr h){ SetWindowPos(h,(IntPtr)(-1),40,40,1300,950,0x10); } // on top: a covered window need not be drawn
 [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l); public static void Close(IntPtr h){ PostMessageW(h,0x10,IntPtr.Zero,IntPtr.Zero); }
 public static string Title(IntPtr h){ var b=new StringBuilder(500); GetWindowTextW(h,b,500); return b.ToString(); }
 // How many of a hundred points in the middle part of the window, as seen on the screen, stand out from the background.
 public static double Full(IntPtr h, string save){ R r; if(!GetWindowRect(h,out r)) return 0; int w=r.r-r.l,g=r.b-r.t; if(w<300||g<300) return 0;
  using(var b=new Bitmap(w,g,PixelFormat.Format32bppRgb)){ using(var c=Graphics.FromImage(b))c.CopyFromScreen(r.l,r.t,0,0,new Size(w,g)); if(!string.IsNullOrEmpty(save)) b.Save(save);
   var d=b.LockBits(new Rectangle(0,0,w,g),ImageLockMode.ReadOnly,PixelFormat.Format32bppRgb); var px=new int[w*g]; Marshal.Copy(d.Scan0,px,0,px.Length); b.UnlockBits(d);
   var many=new int[256]; int n=0; for(int y=g*3/10;y<g*9/10;y++) for(int x=w/4;x<w*3/4;x++){ int v=px[y*w+x]; many[((v>>16&255)*3+(v>>8&255)*6+(v&255))/10]++; n++; }
   int top=0; for(int i=1;i<256;i++) if(many[i]>many[top]) top=i; int off=0; for(int i=0;i<256;i++) if(Math.Abs(i-top)>50) off+=many[i]; return 100.0*off/n; } }
}
'@
$work = Join-Path $env:TEMP "pane-bench-$PID"; New-Item -ItemType Directory $work | Out-Null
$who = [ordered]@{ 'Pane' = @{ exe = $exe; dir = "$work\pane" }; 'Pane, WebView2 only' = @{ exe = $exe; dir = "$work\pane-wv" }; 'Edge' = @{ exe = $edge; dir = "$work\edge" } }
@($who.Keys) | Where-Object { $only -notcontains $_ } | ForEach-Object { $who.Remove($_) }
function Start-One($name, $url) {
    $w = $who[$name]; New-Item -ItemType Directory -Force $w.dir | Out-Null
    if ($name -eq 'Edge') { $a = "--user-data-dir=`"$($w.dir)`" --no-first-run --no-default-browser-check --hide-crash-restore-bubble --disable-sync --disable-features=msImplicitSignin $url" }
    else { Set-Content "$($w.dir)\session.json" $(if ($name -eq 'Pane') { '{}' } else { '{"no_reading":true}' }); $a = "--data `"$($w.dir)`" $url" }
    $p = Start-Process $w.exe -ArgumentList $a -PassThru; $null = $p.Handle; $p
}
# The program and everything it started.
function Family($p) {
    $all = Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId, CreationDate, CommandLine, Name; $in = @($all | Where-Object ProcessId -eq $p.Id); $i = 0
    while ($i -lt $in.Count) { $x = $in[$i]; $in += @($all | Where-Object { $_.ParentProcessId -eq $x.ProcessId -and $_.CreationDate -ge $x.CreationDate }); $i++ }; $in
}
function Memory($p) {
    $f = @(Family $p); $ids = @{}; $f | ForEach-Object { $ids[[int]$_.ProcessId] = 1 }
    $s = Get-CimInstance Win32_PerfRawData_PerfProc_Process -Property IDProcess, WorkingSetPrivate | Where-Object { $ids[[int]$_.IDProcess] } | Measure-Object WorkingSetPrivate -Sum
    @{ MB = [Math]::Round($s.Sum / 1MB); Count = $f.Count; Press = @($f | Where-Object CommandLine -match ' --press').Count; Web = @($f | Where-Object Name -eq 'msedgewebview2.exe').Count }
}
function Stop-One($p) {
    $f = @{}; Family $p | ForEach-Object { $f["$($_.ProcessId) $($_.CreationDate.Ticks)"] = 1 }; $h = [See]::Window($p.Id); if ($h -ne [IntPtr]::Zero) { [See]::Close($h); [void]$p.WaitForExit(5000) }
    foreach ($x in @(Get-CimInstance Win32_Process -Property ProcessId, CreationDate | Where-Object { $_.CreationDate -and $f["$($_.ProcessId) $($_.CreationDate.Ticks)"] })) { Stop-Process -Id $x.ProcessId -Force -ErrorAction SilentlyContinue }; Start-Sleep -Milliseconds 1200 }
function Middle($n) { $s = @($n | Sort-Object); if ($s.Count) { $s[[Math]::Floor(($s.Count - 1) / 2)] } }
# Again when someone used the computer meanwhile: a window that is covered or put away counts for nothing.
function Show-Page($name, $page, $url, $save) { foreach ($try in 1..10) { $was = [See]::Input(); $x = Show-Once $name $page $url $save; if (-not $x.Away -and $x.Ms -and [See]::Input() -eq $was) { return $x }; [Console]::Error.WriteLine("disturbed, again: $page | $name") }; throw "Could not measure $page in $name undisturbed." }
function Show-Once($name, $page, $url, $save) {
    $t = [Diagnostics.Stopwatch]::StartNew(); $p = Start-One $name $url; $h = [IntPtr]::Zero; $ms = 0
    try {
        while ($t.Elapsed.TotalSeconds -lt 40) {
            if ($h -eq [IntPtr]::Zero) { $h = [See]::Window($p.Id); if ($h -ne [IntPtr]::Zero) { [See]::Size($h) } else { Start-Sleep -Milliseconds 15; continue } }
            if ([See]::Title($h) -match $words[$page] -and [See]::Full($h, $null) -gt 1) { $ms = $t.ElapsedMilliseconds; break }
            Start-Sleep -Milliseconds 15
        }
        Start-Sleep 8; $m = Memory $p; if ($save) { $null = [See]::Full($h, $save) }
        [pscustomobject]@{ Page = $page; Browser = $name; Ms = $ms; MB = $m.MB; Processes = $m.Count; Press = $m.Press; Web = $m.Web; Title = [See]::Title($h); Away = [See]::IsIconic($h) }
    } finally { Stop-One $p }
}
$pages = [ordered]@{ 'Wikipedia article' = 'https://en.wikipedia.org/wiki/Newspaper'; 'Rust book chapter' = 'https://doc.rust-lang.org/book/ch04-01-what-is-ownership.html'; 'BBC News' = 'https://www.bbc.com/news'; 'YouTube' = 'https://www.youtube.com/' }
@($pages.Keys) | Where-Object { $_ -notlike "*$site*" } | ForEach-Object { $pages.Remove($_) }
$words = @{ 'Wikipedia article' = 'Newspaper - W'; 'Rust book chapter' = 'Ownership'; 'BBC News' = 'BBC News -'; 'YouTube' = 'YouTube' }
$ten = 'Newspaper', 'Printing_press', 'Typography', 'Paper', 'Book', 'Library', 'Magazine', 'Journalism', 'Ink', 'Printing' | ForEach-Object { "https://en.wikipedia.org/wiki/$_" }
try {
    if ($part -contains 'pages') {
        $r = foreach ($n in 0..$runs) { foreach ($k in $pages.Keys) { foreach ($b in $who.Keys) { $x = Show-Page $b $k $pages[$k] $(if ($n -and $env:PANE_BENCH_PICTURES) { "$env:PANE_BENCH_PICTURES\$k-$b-$n.png" }); if ($n) { $x; [Console]::Error.WriteLine("$n $k | $b | $($x.Ms) ms | $($x.MB) MB | $($x.Processes) processes, press $($x.Press), webview $($x.Web) | $($x.Title)") } } } }
        foreach ($k in $pages.Keys) { foreach ($b in $who.Keys) { $s = @($r | Where-Object { $_.Page -eq $k -and $_.Browser -eq $b }); "$k | $b | $(Middle $s.MB) MB ($(($s.MB | Measure-Object -Minimum).Minimum)-$(($s.MB | Measure-Object -Maximum).Maximum)) | $(Middle $s.Ms) ms ($(($s.Ms | Measure-Object -Minimum).Minimum)-$(($s.Ms | Measure-Object -Maximum).Maximum)) | engine: $(if ($b -eq 'Edge') { 'Edge' } elseif ($s[0].Press -and -not $s[0].Web) { 'press' } elseif ($s[0].Press) { 'press and WebView2' } else { 'WebView2' })" } }
    }
    if ($part -contains 'tabs') {
        $r = foreach ($n in 1..$runs) { foreach ($b in $who.Keys) { foreach ($try in 1..10) {
                $was = [See]::Input(); $p = Start-One $b $ten[0]
                try {
                    Start-Sleep 5; [See]::Size([See]::Window($p.Id)); foreach ($u in $ten[1..9]) { $w = $who[$b]; $a = if ($b -eq 'Edge') { "--user-data-dir=`"$($w.dir)`" $u" } else { "--data `"$($w.dir)`" $u" }; [void](Start-Process $w.exe -ArgumentList $a -PassThru); Start-Sleep -Milliseconds 1500 }
                    Start-Sleep 12; $m = Memory $p; if ([See]::Input() -ne $was) { [Console]::Error.WriteLine("disturbed, again: tabs | $b"); continue }; [pscustomobject]@{ Browser = $b; MB = $m.MB }; [Console]::Error.WriteLine("$n tabs | $b | $($m.MB) MB | $($m.Count) processes, press $($m.Press), webview $($m.Web) | $([See]::Title([See]::Window($p.Id)))")
                    if ($n -eq 1 -and $env:PANE_BENCH_PICTURES) { $null = [See]::Full([See]::Window($p.Id), "$env:PANE_BENCH_PICTURES\tabs-$b.png") }; break
                } finally { Stop-One $p } }
            } }
        foreach ($b in $who.Keys) { $s = @($r | Where-Object Browser -eq $b).MB; "10 Wikipedia tabs | $b | $(Middle $s) MB ($(($s | Measure-Object -Minimum).Minimum)-$(($s | Measure-Object -Maximum).Maximum))" }
    }
} finally { Start-Sleep 1; Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue }
