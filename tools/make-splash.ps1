# Draws assets\icons\splash.png (what shows when SteamVR starts) from tools\icon\*.svg with Microsoft Edge.
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
$Edge = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"
$Icon = ([Uri]"$PSScriptRoot\icon\asprena.svg").AbsoluteUri
$Name = ([Uri]"$PSScriptRoot\icon\name.svg").AbsoluteUri
$Work = Join-Path ([IO.Path]::GetTempPath()) ("asprena-splash-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory $Work | Out-Null
try {
    [IO.File]::WriteAllText("$Work\splash.html", @"
<!DOCTYPE html><style>body{margin:0}img{position:absolute}
div{position:absolute;box-sizing:border-box;width:960px;height:280px;border-radius:64px;background:#211c25;border:2px solid #4a4150}</style>
<div><img src="$Icon" width=200 height=200 style="left:44px;top:38px"><img src="$Name" width=600 height=180 style="left:290px;top:58px"></div>
"@)
    $edgeArgs = "--headless", "--disable-gpu", "--hide-scrollbars", "--force-device-scale-factor=1",
        "--default-background-color=00000000", "--user-data-dir=`"$Work\profile`"", "--window-size=960,280",
        "--screenshot=`"$Root\assets\icons\splash.png`"", ([Uri]"$Work\splash.html").AbsoluteUri
    Start-Process $Edge -ArgumentList $edgeArgs -Wait -WindowStyle Hidden
} finally {
    Start-Sleep -Milliseconds 500
    Remove-Item -Recurse -Force $Work -ErrorAction SilentlyContinue
}
