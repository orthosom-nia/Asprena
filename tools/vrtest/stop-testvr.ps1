# Stops the test SteamVR started by start-testvr.ps1.
# It only acts when the vrserver recorded by start-testvr.ps1 is still the one running,
# so a real VR session is never killed.
$marker = (Resolve-Path "$PSScriptRoot\..\..").Path + '\target\vrtest\vrserver.pid'
if (-not (Test-Path $marker)) { "no test SteamVR recorded"; return }
$testPid = [int](Get-Content $marker)
$running = Get-Process vrserver -ErrorAction SilentlyContinue
# If the test SteamVR quit during the tests, a test process (it has the test environment)
# may have started another one. That one is ours too: its vrmonitor names our program.
$ours = Get-CimInstance Win32_Process -Filter "Name='vrmonitor.exe'" |
    Where-Object { $_.CommandLine -match '-startupexename (asprena|vrprobe)\.exe' }
if ($running -and $ours -and -not ($running | Where-Object Id -eq $testPid)) {
    "the test SteamVR was restarted by a test program; stopping that one"
    $running = $running | Select-Object -First 1
    $testPid = $running.Id
}
if (-not ($running | Where-Object Id -eq $testPid)) {
    Remove-Item $marker
    if ($running) { "vrserver is running but it is not the test instance; leaving it." } else { "test SteamVR already stopped" }
    return
}
foreach ($n in 'vrmonitor','vrdashboard','vrcompositor','vrwebhelper','vrserver','vrstartup') {
    Get-Process $n -ErrorAction SilentlyContinue | Stop-Process -Force
}
Remove-Item $marker
"stopped"
