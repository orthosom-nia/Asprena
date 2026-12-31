# Runs the old app (target\release\asprena.exe) once, away from the real settings:
# a portable copy in a temporary folder (config, logs and plugins next to the exe), no
# SteamVR (--no-vr), $Seconds seconds of frames (--smoke-test), with the example web plugin
# installed. Prints what the plugins reported and fails if the app or the plugin failed.
# Build first: cargo build --release -p asprena-app -p asprena-example-web
param([int]$Seconds = 15, [switch]$Keep)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot\..").Path
$rel = "$root\target\release"
$dir = Join-Path ([IO.Path]::GetTempPath()) "asprena-smoke-$PID"
New-Item -ItemType Directory -Force "$dir\plugins\web", "$dir\config\plugin-settings" | Out-Null
Copy-Item "$rel\asprena.exe" $dir
Copy-Item -Recurse "$root\assets" "$dir\assets"
New-Item -ItemType File "$dir\asprena.portable" | Out-Null
Copy-Item "$rel\asprena_example_web.dll", "$root\tests\plugins\web\plugin.toml" "$dir\plugins\web"
# Open the page at start, so the run shows the plugin opening its panel.
[IO.File]::WriteAllText("$dir\config\plugin-settings\asprena.web.toml", "open_at_start = `"true`"`n")

$env:ASPRENA_ISOLATED = '1'
$p = Start-Process "$dir\asprena.exe" -ArgumentList '--smoke-test', '--no-vr', "--smoke-seconds=$Seconds" -PassThru -Wait -WindowStyle Minimized
$log = Get-ChildItem "$dir\logs" -Filter *.log -ErrorAction SilentlyContinue | Sort-Object LastWriteTime | Select-Object -Last 1
if (-not $log) { throw "no log in $dir\logs (exit code $($p.ExitCode))" }
$lines = Get-Content $log.FullName -Encoding UTF8
$lines | Where-Object { $_ -match 'smoke test|plugin|ERROR|WARN' }
if (-not $Keep) { Remove-Item -Recurse -Force $dir } else { "kept $dir" }
if ($p.ExitCode -ne 0) { throw "asprena exited with $($p.ExitCode)" }
if (-not ($lines -match 'smoke test complete')) { throw 'the smoke test did not finish' }
if (-not ($lines -match 'plugin asprena.web running=true')) { throw 'the web plugin did not run' }
# Without VR there is no head position: the page is made, and its panel waits for VR
# (tools\vrtest checks the panel).
if (-not ($lines -match 'page ready; waiting for the head|page open on panel')) { throw 'the web plugin did not make its page' }
