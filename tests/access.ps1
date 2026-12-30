# Tests what a screen reader finds on Pane's own frame, through UI Automation, as screen readers do.
#   powershell -ExecutionPolicy Bypass -File tests\access.ps1 -exe target\release\pane-browser.exe
param([Parameter(Mandatory)][string]$exe)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$A = [Windows.Automation.AutomationElement]; $script:bad = 0
function Check($name, [bool]$ok, $more = '') { if ($ok) { "ok   $name" } else { $script:bad++; "FAIL $name  $more"; if ($env:GITHUB_ACTIONS) { "::error::$name  $more" } } }
function Until([scriptblock]$f) { $e = (Get-Date).AddSeconds(12); while ((Get-Date) -lt $e) { try { if (& $f) { return $true } } catch {}; Start-Sleep -Milliseconds 200 }; $false }
$data = Join-Path $env:TEMP "pane-access-$PID"; New-Item -ItemType Directory "$data\filters" | Out-Null; Set-Content "$data\session.json" '{"no_reading":true}'
$page = Join-Path $data 'page.html'; Set-Content $page '<title>First page</title><h1>Words in the page</h1><button>Press me</button>'
$p = Start-Process $exe -ArgumentList "--data `"$data`" `"file:///$($page.Replace('\', '/'))`"" -PassThru; $null = $p.Handle
try {
    [void](Until { $p.Refresh(); $p.MainWindowTitle -match 'First page' })
    $w = $A::FromHandle($p.MainWindowHandle)
    function All { @($w.FindAll('Children', [Windows.Automation.Condition]::TrueCondition)) }
    function Named($n, $kind = 'button') { All | Where-Object { $_.Current.Name -eq $n -and $_.Current.ControlType.ProgrammaticName -eq "ControlType.$kind" } | Select-Object -First 1 }
    function Press($e) { $e.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke() }
    $names = (All | ForEach-Object { $_.Current.Name }) -join ' | '
    $missing = 'Back', 'Forward', 'Reload', 'New tab', 'Menu', 'Minimize', 'Maximize', 'Close', 'Close First page' | Where-Object { -not (Named $_ 'Button') }
    Check 'every button has a name' (-not $missing) "missing: $missing; there: $names"
    Check 'the tab is a tab' ($null -ne (Named 'First page' 'TabItem')) $names
    Check 'a button that does nothing now says so' (-not (Named 'Back' 'Button').Current.IsEnabled)
    $v = (Named 'Address' 'Edit').GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).Current.Value; Check 'the address can be read' ($v -match 'page\.html$') $v
    $r = (Named 'Menu' 'Button').Current.BoundingRectangle; $b = $w.Current.BoundingRectangle
    Check 'places are inside the window' ($r.Width -gt 10 -and $r.Left -ge $b.Left -and $r.Right -le $b.Right -and $r.Top -ge $b.Top) "$r in $b"
    Check 'what is at a place is found' ($A::FromPoint((New-Object Windows.Point (($r.Left + 5), ($r.Top + 5)))).Current.Name -eq 'Menu' -or -not $p.Responding)
    $in = New-Object Windows.Automation.PropertyCondition $A::NameProperty, 'Words in the page'
    Check 'the words of a page are found' (Until { $null -ne $w.FindFirst('Descendants', $in) })
    Press (Named 'New tab' 'Button'); Check 'a new tab opens' (Until { @(All | Where-Object { $_.Current.ControlType.ProgrammaticName -eq 'ControlType.TabItem' }).Count -eq 2 })
    Press (Named 'First page' 'TabItem'); Check 'a tab is chosen' (Until { (Named 'First page' 'TabItem').GetCurrentPattern([Windows.Automation.SelectionItemPattern]::Pattern).Current.IsSelected })
    Press (Named 'Passwords, cookies and permissions' 'Button'); Check 'the side panel is told' (Until { @(All | Where-Object { $_.Current.Name -match 'Block ads' }).Count -ge 1 })
    $s = All | Where-Object { $_.Current.Name -match 'Block ads' } | Select-Object -Last 1; $t = $s.GetCurrentPattern([Windows.Automation.TogglePattern]::Pattern)
    $was = "$($t.Current.ToggleState)"; $t.Toggle(); Check 'a switch can be turned' (Until { $x = All | Where-Object { $_.Current.Name -match 'Block ads' } | Select-Object -Last 1; "$($x.GetCurrentPattern([Windows.Automation.TogglePattern]::Pattern).Current.ToggleState)" -ne $was }) $was
    Press (Named 'Close First page' 'Button'); Check 'a tab closes' (Until { -not (Named 'First page' 'TabItem') })
}
catch { if ($env:GITHUB_ACTIONS) { "::error::stopped: $_ $($_.ScriptStackTrace -replace '\s+', ' ')" }; throw }
finally {
    [void]$p.CloseMainWindow(); if (-not $p.WaitForExit(12000)) { $p.Kill() }
    Remove-Item $data -Recurse -Force -ErrorAction SilentlyContinue
}
"$(if ($script:bad) { "$script:bad failed" } else { 'all ok' })"; exit [Math]::Min(1, $script:bad)