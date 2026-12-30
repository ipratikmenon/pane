# Builds the fuzzer so that it sees which code each page reaches, and lets several of them look for crashes.
#   powershell -ExecutionPolicy Bypass -File tests\guided.ps1 [-seconds 60] [-n 4] [-from 1] [-target FOLDER]
param([int]$seconds = 60, [int]$n = 4, [int]$from = 1, [string]$target)
$press = Join-Path (Split-Path $PSScriptRoot) 'press'
if (-not $target) { $target = Join-Path $press 'target\guided' }
$env:RUSTFLAGS = '--cfg guided -C passes=sancov-module -C llvm-args=-sanitizer-coverage-level=3 -C llvm-args=-sanitizer-coverage-trace-pc -C overflow-checks=on -C debug-assertions=on'
# With a target named, the flags stay away from programs that only help to build.
cargo build --release --example fuzz --target x86_64-pc-windows-msvc --config profile.release.lto=false --config profile.release.codegen-units=16 --config profile.release.strip=false --manifest-path "$press\Cargo.toml" --target-dir $target
$built = $LASTEXITCODE; $env:RUSTFLAGS = $null
if ($built) { exit $built }
$exe = Join-Path $target 'x86_64-pc-windows-msvc\release\examples\fuzz.exe'; $bad = 0
$all = $from..($from + $n - 1) | ForEach-Object { $p = Start-Process $exe -ArgumentList "$_ $seconds --guided" -NoNewWindow -PassThru; $null = $p.Handle; $p }
foreach ($p in $all) { $p.WaitForExit(); if ($p.ExitCode) { $bad++ } }
if ($bad) { "$bad of $n ended with a crash. Their pages: $env:TEMP\press-guided-*.html"; exit 1 }