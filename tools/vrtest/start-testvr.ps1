# Starts SteamVR in an isolated test environment (null HMD driver, our test drivers only).
# The user's real SteamVR config and external drivers are not touched:
# everything is redirected with VR_PATHREG_OVERRIDE / VR_CONFIG_PATH / VR_LOG_PATH.
#
# Usage: . .\tools\vrtest\start-testvr.ps1   (dot-source to keep the env vars for child processes)
#        Stop with tools\vrtest\stop-testvr.ps1
param([string[]]$Drivers = @("$((Resolve-Path "$PSScriptRoot\..\..").Path)\target\vrtest\drivers\asprena_test"))

$ErrorActionPreference = 'Stop'
$root = Resolve-Path "$PSScriptRoot\..\.."
$env_dir = Join-Path $root 'target\vrtest'
$cfg = Join-Path $env_dir 'config'
$log = Join-Path $env_dir 'logs'
New-Item -ItemType Directory -Force $cfg, $log | Out-Null

$real = Get-Content "$env:LOCALAPPDATA\openvr\openvrpaths.vrpath" -Raw | ConvertFrom-Json
$runtime = $real.runtime[0]

if (Get-Process vrserver -ErrorAction SilentlyContinue) {
    throw "SteamVR is already running (maybe the user's VR session). Not starting the test environment."
}

$pathreg = [ordered]@{
    config           = @("$cfg\")
    external_drivers = @($Drivers)
    jsonid           = 'vrpathreg'
    log              = @("$log\")
    runtime          = @($runtime)
    version          = 1
}
$pathregFile = Join-Path $env_dir 'openvrpaths.vrpath'
$pathreg | ConvertTo-Json | Set-Content $pathregFile -Encoding utf8

$settings = [ordered]@{
    steamvr     = [ordered]@{
        forcedDriver            = 'null'
        activateMultipleDrivers = $true
        requireHmd              = $true
        enableHomeApp           = $false
        showMirrorView          = $false
        startMonitorFromAppLaunch = $false
        startCompositorFromAppLaunch = $true
        startDashboardFromAppLaunch = $false
        enableSafeMode          = $false
        blockedDrivers          = @()
    }
    driver_null = [ordered]@{
        enable       = $true
        windowX      = 0
        windowY      = 0
        windowWidth  = 320
        windowHeight = 180
        renderWidth  = 1024
        renderHeight = 1024
        displayFrequency = 90.0
    }
    dashboard   = [ordered]@{ enableDashboard = $false }
    # The null headset never moves: without this it goes to standby, and Asprena then takes no pictures.
    power       = [ordered]@{ turnOffScreensTimeout = 36000; pauseCompositorOnStandby = $false }
    driver_asprena_test = [ordered]@{ enable = $true }
    driver_vrlink = [ordered]@{ enable = $false }
}
$settings | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $cfg 'steamvr.vrsettings') -Encoding utf8

$env:VR_PATHREG_OVERRIDE = $pathregFile
$env:VR_CONFIG_PATH = "$cfg\"
$env:VR_LOG_PATH = "$log\"

Start-Process (Join-Path $runtime 'bin\win64\vrstartup.exe') -WindowStyle Minimized
for ($i = 0; $i -lt 60; $i++) {
    if (Get-Process vrserver -ErrorAction SilentlyContinue) { break }
    Start-Sleep -Milliseconds 500
}
Start-Sleep 3
Get-Process steamvr_room_setup -ErrorAction SilentlyContinue | Stop-Process -Force
$vs = Get-Process vrserver -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $vs) { throw "test SteamVR did not start; see $log" }
Set-Content (Join-Path $env_dir 'vrserver.pid') $vs.Id

# Ready = a client sees the HMD and both test controllers (up to 30 s).
$probe = Join-Path $env_dir 'probe\vrprobe.exe'
if (Test-Path $probe) {
    $ready = $false
    for ($i = 0; $i -lt 60 -and -not $ready; $i++) {
        $lines = & $probe (Join-Path $root 'runtime\openvr_api.dll') 2>$null | Where-Object { $_ -like 'dev *valid=1*' }
        $ready = @($lines).Count -ge 3
        if (-not $ready) { Start-Sleep -Milliseconds 500 }
    }
    if (-not $ready) { throw "test SteamVR started but the devices did not appear; see $log" }
}
# vrmonitor sometimes crashes a few seconds after start (an access violation in SteamVR,
# 2026-12-07), which takes the whole test SteamVR down. Make sure it is still up.
Start-Sleep 4
if (-not (Get-Process -Id $vs.Id -ErrorAction SilentlyContinue) -or -not (Get-Process vrmonitor -ErrorAction SilentlyContinue)) {
    foreach ($n in 'vrmonitor','vrdashboard','vrcompositor','vrwebhelper','vrserver','vrstartup') {
        Get-Process $n -ErrorAction SilentlyContinue | Stop-Process -Force
    }
    Remove-Item (Join-Path $env_dir 'vrserver.pid') -ErrorAction SilentlyContinue
    throw "test SteamVR went down right after starting"
}
$ErrorActionPreference = 'Continue'
"test SteamVR: vrserver pid $($vs.Id)"
