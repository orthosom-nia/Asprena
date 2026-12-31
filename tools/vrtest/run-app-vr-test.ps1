# The app (target\release\asprena.exe) in the isolated test SteamVR, with DLL plugins:
# - a portable copy in a temporary folder (its own config, logs, plugins), started with
#   ASPRENA_ISOLATED (registers nothing with SteamVR or Windows), LOCALAPPDATA in the folder;
# - plugins: the C test plugin (a screen in space, an action with a default binding) and
#   the web example (a page on an input panel, opened at start);
# - checks through the probe and the test controllers: both overlays are shown with a
#   frame; the ray on the test screen reaches the plugin; right B twice fires its action.
# Stops only what it started, then checks Steam's config files are as before.
# Build first: cargo build --release -p asprena-app -p asprena-example-web
param([switch]$Keep)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot\..\..").Path
Set-Location $root

$steamCfg = 'C:\Program Files (x86)\Steam\config'
$watch = 'steamvr.vrsettings', 'config.vdf', 'steamapps.vrmanifest', 'virtualgamepadinfo.txt', 'appconfig.json'
$before = @{}
foreach ($n in $watch) { $before[$n] = (Get-FileHash "$steamCfg\$n").Hash }

& "$PSScriptRoot\driver\build-driver.ps1" | Out-Null
& "$PSScriptRoot\probe\build-probe.ps1" | Out-Null
& "$root\tools\build-test-plugins.ps1" | Out-Null

# The portable copy.
$rel = "$root\target\release"
$dir = Join-Path ([IO.Path]::GetTempPath()) "asprena-vrtest-app-$PID"
New-Item -ItemType Directory -Force "$dir\plugins\web", "$dir\plugins\ok", "$dir\config\plugin-settings", "$dir\localappdata" | Out-Null
Copy-Item "$rel\asprena.exe" $dir
Copy-Item -Recurse "$root\assets" "$dir\assets"
New-Item -ItemType File "$dir\asprena.portable" | Out-Null
Copy-Item "$rel\asprena_example_web.dll", "$root\tests\plugins\web\plugin.toml" "$dir\plugins\web"
Copy-Item "$root\target\testplugins\ok\*" "$dir\plugins\ok"
[IO.File]::WriteAllText("$dir\config\plugin-settings\asprena.web.toml", "open_at_start = `"true`"`n")
# Debug log: where each ray points (the ray test reads it when it fails).
[IO.File]::WriteAllText("$dir\config\config.toml", "version = 7`n`n[general]`nlog_level = `"debug`"`n`n[input]`npointer_smoothing = 0.0`n")

function Send-Driver([string]$cmd) {
    $u = New-Object Net.Sockets.UdpClient
    try {
        $u.Client.ReceiveTimeout = 2000
        $b = [Text.Encoding]::ASCII.GetBytes($cmd)
        [void]$u.Send($b, $b.Length, '127.0.0.1', 47800)
        $ep = New-Object Net.IPEndPoint([Net.IPAddress]::Any, 0)
        $r = [Text.Encoding]::ASCII.GetString($u.Receive([ref]$ep))
        if ($r -ne 'ok') { throw "driver: $cmd -> $r" }
    } finally { $u.Close() }
}
function Read-Log { $f = Get-ChildItem "$dir\logs" -Filter *.log -ErrorAction SilentlyContinue | Select-Object -Last 1; if ($f) { Get-Content $f.FullName -Encoding UTF8 } else { @() } }
function Wait-Log([string]$pattern, [int]$seconds = 20) {
    $end = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $end) { if ((Read-Log) -match $pattern) { return $true }; Start-Sleep -Milliseconds 300 }
    return $false
}
function Probe([string]$key) {
    & "$root\target\vrtest\probe\vrprobe.exe" "$root\runtime\openvr_api.dll" --overlay $key 2>&1 | Where-Object { "$_" -like 'overlay*' }
}

$results = [ordered]@{}
try { . "$PSScriptRoot\start-testvr.ps1" } catch {
    "$_; trying once more"
    Start-Sleep 3
    . "$PSScriptRoot\start-testvr.ps1"
}
$ErrorActionPreference = 'Continue'
$app = $null
try {
    # Hands still and pointing at the ceiling (at nothing) until the ray test.
    $up = '0.7071068 0.7071068 0 0'
    Send-Driver "pose left -0.2 1.0 -0.3  $up"
    Send-Driver "pose right 0.3 1.0 -0.3  $up"
    $env:ASPRENA_ISOLATED = '1'
    $realLocal = $env:LOCALAPPDATA
    $env:LOCALAPPDATA = "$dir\localappdata"
    $app = Start-Process "$dir\asprena.exe" -PassThru -WindowStyle Minimized
    $env:LOCALAPPDATA = $realLocal
    $results['app connects to SteamVR'] = Wait-Log 'SteamVR connected|vr.*connected' 30
    $results['test plugin loaded'] = Wait-Log 'plugin test.ok .* loaded' 10
    $results['web page open on a panel'] = Wait-Log 'page open on panel' 30
    # The deck starts hidden (and with it the desktop panels): left X twice shows it.
    foreach ($i in 1, 2) {
        Send-Driver 'button left x 1'; Start-Sleep -Milliseconds 80
        Send-Driver 'button left x 0'; Start-Sleep -Milliseconds 120
    }
    Start-Sleep 2
    $screen = Probe 'dev.asprena.plugin.test.ok.panel'
    "probe test screen: $screen"
    $results['test screen shown with a frame'] = ("$screen" -match 'visible=1') -and -not ("$screen" -match 'texture=0x0')
    # The page's panel number, from the log (the test plugin opened one before it).
    $webId = ((Read-Log) -match 'page open on panel (\d+)' | Select-Object -Last 1) -replace '.*page open on panel (\d+).*', '$1'
    $web = Probe "dev.asprena.panel:ldp-$webId"
    "probe web panel: $web"
    $results['web panel shown with a frame'] = ("$web" -match 'visible=1') -and -not ("$web" -match 'texture=0x0')

    # Ray: the right hand 0.5 m in front of the test screen's centre, pointing at it. The
    # Touch profile's tip points 39 degrees below the grip (measured), so the hand tilts up by that.
    Send-Driver 'pose right -0.5 1.0 -0.3  0.9418 0.3363 0 0'
    $results['ray reaches the test screen'] = Wait-Log 'testplug: pointer enter hand=1' 5
    Send-Driver 'value right trigger 1'; Send-Driver 'button right trigger 1'
    Start-Sleep -Milliseconds 300
    Send-Driver 'button right trigger 0'; Send-Driver 'value right trigger 0'
    $results['trigger on the test screen'] = Wait-Log 'testplug: pointer down hand=1 button=0' 5
    Send-Driver "pose right 0.3 1.0 -0.3  $up"

    # The test plugin's default binding: right B twice.
    foreach ($i in 1, 2) {
        Send-Driver 'button right b 1'; Start-Sleep -Milliseconds 80
        Send-Driver 'button right b 0'; Start-Sleep -Milliseconds 120
    }
    $results['right B twice fires the action'] = Wait-Log 'testplug: action pressed=1 toggle' 5
} finally {
    if ($app -and -not $app.HasExited) { Stop-Process -Id $app.Id -Force }
    Remove-Item Env:ASPRENA_ISOLATED -ErrorAction SilentlyContinue
    & "$PSScriptRoot\stop-testvr.ps1"
}
(Read-Log) | Where-Object { $_ -match 'ERROR|WARN|plugin|testplug|ray ' } | Select-Object -Last 40
# steamapps.vrmanifest is Steam's own list of its games, rewritten when SteamVR starts: shown, not counted.
foreach ($n in $watch) {
    $same = $before[$n] -eq (Get-FileHash "$steamCfg\$n").Hash
    if ($n -eq 'steamapps.vrmanifest') { "steam config $n unchanged: $same (Steam rewrites it; not counted)" } else { $results["steam config $n unchanged"] = $same }
}
$failed = 0
foreach ($k in $results.Keys) { $ok = [bool]$results[$k]; if (-not $ok) { $failed++ }; "{0}  {1}" -f ($(if ($ok) { 'PASS' } else { 'FAIL' })), $k }
if (-not $Keep) { Remove-Item -Recurse -Force $dir -ErrorAction SilentlyContinue } else { "kept $dir" }
exit $failed
