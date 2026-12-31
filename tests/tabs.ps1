# Tests the tab menu: search, closed tabs, order, workspaces. Works it through UI Automation, as a screen reader would.
#   powershell -ExecutionPolicy Bypass -File tests\tabs.ps1 -exe target\release\pane-browser.exe [-pictures FOLDER]
param([Parameter(Mandatory)][string]$exe, [string]$pictures)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices; using System.Text;
public static class T {
 delegate bool P(IntPtr h, IntPtr l); [StructLayout(LayoutKind.Sequential)] public struct R { public int l,t,r,b; }
 [DllImport("user32.dll")] static extern bool EnumWindows(P p, IntPtr l); [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetClassNameW(IntPtr h, StringBuilder b, int n); [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern IntPtr FindWindowExW(IntPtr p, IntPtr a, string c, string t); [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern IntPtr SendMessageW(IntPtr h, uint m, IntPtr w, string s);
 [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l); [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint f); [DllImport("user32.dll")] static extern bool SetProcessDPIAware();
 static T(){ SetProcessDPIAware(); }
 public static IntPtr Find(int pid, string c){ IntPtr f=IntPtr.Zero; EnumWindows((h,l)=>{ uint p; GetWindowThreadProcessId(h,out p); var b=new StringBuilder(99); GetClassNameW(h,b,99); if(p==pid&&b.ToString()==c){ f=h; return false; } return true; },IntPtr.Zero); return f; }
 public static IntPtr Edit(IntPtr h){ return FindWindowExW(h,IntPtr.Zero,"EDIT",null); }
 public static void Type(IntPtr h, string s){ SendMessageW(h,0xC,IntPtr.Zero,s); }
 public static void Key(IntPtr h, int k){ PostMessageW(h,0x100,(IntPtr)k,IntPtr.Zero); }
}
'@
$A = [Windows.Automation.AutomationElement]; $script:bad = 0; $script:shots = 0
function Check($name, $ok, $more = '') { $ok = [bool]$ok; if ($ok) { "ok   $name" } else { $script:bad++; "FAIL $name  $more"; if ($env:GITHUB_ACTIONS) { "::error::$name  $more" } } }
function Until([scriptblock]$f, $sec = 12) { $e = (Get-Date).AddSeconds($sec); while ((Get-Date) -lt $e) { try { if (& $f) { return $true } } catch {}; Start-Sleep -Milliseconds 150 }; $false }
# Names and kinds come along in one go: asking for each is slow.
$ask = New-Object Windows.Automation.CacheRequest; $ask.Add($A::NameProperty); $ask.Add($A::ControlTypeProperty)
function Parts($h) { $x = $ask.Activate(); try { @($A::FromHandle($h).FindAll('Children', [Windows.Automation.Condition]::TrueCondition)) } finally { $x.Dispose() } }
function Press($h, $like) { $x = Parts $h | Where-Object { $_.Cached.Name -like $like } | Select-Object -First 1; if (-not $x) { throw "There is no '$like' in: $((Names $h) -join ' | ')" }; $x.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke(); Start-Sleep -Milliseconds 250 }
function Names($h) { Parts $h | ForEach-Object { $_.Cached.Name } }
function Menu { [T]::Find($p.Id, 'PaneTabs') }
function Open-Menu { Start-Sleep -Milliseconds 500; Press $main 'Search tabs'; if (-not (Until { (Menu) -ne 0 })) { throw 'The tab menu did not open' }; Start-Sleep -Milliseconds 200 }
function Tabs { @(Parts $main | Where-Object { $_.Cached.ControlType.ProgrammaticName -eq 'ControlType.TabItem' } | ForEach-Object { $_.Cached.Name }) }
function Shot($h, $name) { if (-not $pictures) { return }; $r = New-Object T+R; [void][T]::GetWindowRect($h, [ref]$r); $b = New-Object Drawing.Bitmap ($r.r - $r.l), ($r.b - $r.t); $g = [Drawing.Graphics]::FromImage($b); $dc = $g.GetHdc(); [void][T]::PrintWindow($h, $dc, 2); $g.ReleaseHdc($dc); $g.Dispose(); $b.Save("$pictures\$name.png"); $b.Dispose() }
function Start-Pane($url) { $script:p = Start-Process $exe -ArgumentList "--data `"$data`" $url" -PassThru; $null = $p.Handle; if (-not (Until { [T]::Find($p.Id, 'PaneBrowser') -ne 0 })) { throw 'Pane did not start' }; $script:main = [T]::Find($p.Id, 'PaneBrowser') }
function Stop-Pane { [void][T]::PostMessageW($main, 0x10, 0, 0); if (-not $p.WaitForExit(12000)) { $p.Kill() } }
function More($url) { [void](Start-Process $exe -ArgumentList "--data `"$data`" $url" -PassThru).WaitForExit(8000) }
$data = Join-Path $env:TEMP "pane-tabs-$PID"; New-Item -ItemType Directory "$data\filters" | Out-Null
$port = Get-Random -Minimum 20000 -Maximum 40000; $site = "http://localhost:$port"
$web = Start-Job -ArgumentList $port { param($port) $l = New-Object Net.HttpListener; $l.Prefixes.Add("http://localhost:$port/"); $l.Start(); while ($true) { $c = $l.GetContext(); $n = $c.Request.Url.AbsolutePath.Trim('/'); if ($n -eq 'quit') { $c.Response.Close(); break }; $b = [Text.Encoding]::UTF8.GetBytes("<!doctype html><title>$n page</title><body><h1>$n</h1><p>$('Words to read here, as in any article one opens. ' * 100)"); $c.Response.ContentType = 'text/html'; try { $c.Response.OutputStream.Write($b, 0, $b.Length); $c.Response.Close() } catch {} } }
try {
    Start-Pane "$site/Apple"; [void](Until { (Tabs) -contains 'Apple page' }); foreach ($n in 'Banana', 'Cherry') { More "$site/$n"; [void](Until { (Tabs) -contains "$n page" }) }
    Check 'three tabs are open' ((Tabs).Count -eq 3) (Tabs)
    Press $main 'Close Banana page'; [void](Until { (Tabs).Count -eq 2 })
    Open-Menu; $m = Menu; $n = Names $m; Shot $m 'menu'
    Check 'commands, both lists and the closed tab are there' (($n -contains 'Turn on vertical tabs') -and ($n -contains 'Organize tabs') -and ($n -contains 'Manage workspaces') -and ($n -like 'Open Tabs*') -and ($n -like 'Recently Closed*') -and ($n -like 'Banana page, localhost | just now')) ($n -join ' | ')
    Press $m 'Open Tabs*'; $n = Names $m; Shot $m 'menu-open'; Check 'open tabs unfold' (($n -like 'Apple page, *') -and ($n -contains 'Close Cherry page')) ($n -join ' | ')
    [T]::Type([T]::Edit($m), 'cherr'); $n = Names $m; Shot $m 'menu-search'; Check 'a search leaves what fits' (($n -like 'Cherry page, *') -and -not ($n -like 'Apple page*') -and -not ($n -like 'Banana page*')) ($n -join ' | ')
    [T]::Type([T]::Edit($m), 'apple'); [T]::Key([T]::Edit($m), 13); Check 'Enter goes to the tab that was found' ((Until { (Menu) -eq 0 }) -and (Until { (Get-Process -Id $p.Id).MainWindowTitle -like 'Apple page*' })) (Get-Process -Id $p.Id).MainWindowTitle
    Open-Menu; Press (Menu) 'Banana page, *'; Check 'a closed tab comes back' ((Until { (Tabs) -contains 'Banana page' }) -and (Menu) -eq 0) (Tabs)
    Open-Menu; Press (Menu) 'Organize tabs'; Check 'tabs of one site come into a group' (Until { (Names $main) -like 'Group localhost*' }) ((Names $main) -join ' | ')
    Shot $main 'window'
    Open-Menu; Press (Menu) 'Turn on vertical tabs'; Open-Menu; $m = Menu; Check 'tabs go to the side' ((Names $m) -contains 'Turn off vertical tabs'); Shot $main 'window-vertical'; Press $m 'Turn off vertical tabs'
    Open-Menu; $m = Menu; Press $m 'Manage workspaces'; Shot $m 'workspaces'; Check 'the workspace is told' ((Names $m) -like 'Main, Open now, 3 tabs') ((Names $m) -join ' | ')
    Press $m 'New workspace'; Check 'a new workspace is empty' (Until { (Tabs).Count -eq 1 -and @(Tabs)[0] -eq 'New tab' }) (Tabs)
    $e = [T]::Edit($main); [T]::Type($e, 'Trip'); [T]::Key($e, 13); Start-Sleep -Milliseconds 400
    More "$site/Date"; [void](Until { (Tabs) -contains 'Date page' })
    Open-Menu; $m = Menu; Press $m 'Manage workspaces'; $n = Names $m; Shot $m 'workspaces-two'; Check 'it has its name, and the other one is kept' (($n -like 'Trip, Open now*') -and ($n -contains 'Main, 3 tabs')) ($n -join ' | ')
    Press $m 'Main, 3 tabs'; Check 'the first one comes back with its tabs and group' ((Until { (Tabs).Count -eq 3 }) -and (Names $main) -like 'Group localhost*') (Tabs)
    Press $main 'Close Cherry page'; Stop-Pane
    Start-Pane ''; [void](Until { (Tabs).Count -eq 2 }); Open-Menu; $m = Menu; Check 'closed tabs are known after a restart' ((Names $m) -like 'Cherry page, *') ((Names $m) -join ' | ')
    Press $m 'Clear this list'; Check 'clearing asks again' ((Names $m) -contains 'Press again to clear this list'); Press $m 'Press again*'; Check 'and then clears' ((Names $m) -contains 'Nothing closed yet')
    Press $m 'Manage workspaces'; Check 'workspaces are known after a restart' ((Names $m) -like 'Trip, 1 tab*') ((Names $m) -join ' | '); Press $m 'Close Trip'; Press $m 'Close Trip'; Check 'a workspace closes at the second press' (-not ((Names $m) -like 'Trip*'))
    [T]::Key($m, 27); Start-Sleep -Milliseconds 400; Check 'Escape leads back to the tabs' ((Names $m) -contains 'Organize tabs'); [T]::Key([T]::Edit($m), 27); Check 'and then closes the menu' (Until { (Menu) -eq 0 })
    Stop-Pane; Check 'what was cleared is not on disk' ((Get-Content "$data\closed.json" -Raw) -eq '[]' -and (Get-Content "$data\workspaces.json" -Raw) -eq '[]')
    $data = "$data-private"; $p = Start-Process $exe -ArgumentList "--private --data `"$data`" $site/Secret" -PassThru; $null = $p.Handle; [void](Until { [T]::Find($p.Id, 'PaneBrowser') -ne 0 }); $main = [T]::Find($p.Id, 'PaneBrowser'); [void](Until { (Tabs) -contains 'Secret page' })
    Press $main 'New tab'; Press $main 'Close Secret page'; Open-Menu; $n = Names (Menu); Check 'a private window keeps no closed tabs and has no workspaces' (-not ($n -like 'Secret*') -and $n -notcontains 'Manage workspaces') ($n -join ' | ')
    [T]::Key([T]::Edit((Menu)), 27); Start-Sleep -Milliseconds 300; Stop-Pane; Check 'and writes nothing' (-not (Test-Path "$data\closed.json"))
}
catch { $script:bad++; "FAIL stopped: $_ $($_.ScriptStackTrace -replace '\s+', ' ')"; if ($env:GITHUB_ACTIONS) { "::error::stopped: $_ $($_.ScriptStackTrace -replace '\s+', ' ')" } }
finally {
    if ($p -and -not $p.HasExited) { $p.Kill() }
    # It waits for a request: stopping it without one takes minutes.
    try { [void](Invoke-WebRequest "$site/quit" -UseBasicParsing -TimeoutSec 5) } catch {}; [void](Wait-Job $web -Timeout 10); Remove-Job $web -Force
    foreach ($x in ($data -replace '-private$'), "$($data -replace '-private$')-private") { Remove-Item -LiteralPath $x -Recurse -Force -ErrorAction SilentlyContinue }
}
"$(if ($script:bad) { "$script:bad failed" } else { 'all ok' })"; exit [Math]::Min(1, $script:bad)
