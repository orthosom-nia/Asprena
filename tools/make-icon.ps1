# Draws assets\icons\asprena.png and asprena.ico from tools\icon\*.svg with Microsoft Edge.
# asprena-small.svg is for 24 px and below: wider gaps, so that the pieces stay apart.
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
$Root = Split-Path -Parent $PSScriptRoot
$Out = Join-Path $Root "assets\icons"
$Sizes = 16, 20, 24, 32, 40, 48, 64, 256
$Edge = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"
$Work = Join-Path ([IO.Path]::GetTempPath()) ("asprena-icon-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory $Work | Out-Null
try {
    # All sizes on one transparent sheet, one below the other.
    $html = '<!DOCTYPE html><style>body{margin:0}img{position:absolute;left:0}</style>'
    $top = 0
    foreach ($s in $Sizes) {
        $name = if ($s -le 24) { "asprena-small" } else { "asprena" }
        $src = ([Uri](Join-Path $PSScriptRoot "icon\$name.svg")).AbsoluteUri
        $html += "<img src='$src' width=$s height=$s style='top:${top}px'>"
        $top += $s
    }
    [IO.File]::WriteAllText("$Work\sheet.html", $html)
    $edgeArgs = "--headless", "--disable-gpu", "--hide-scrollbars", "--force-device-scale-factor=1",
        "--default-background-color=00000000", "--user-data-dir=`"$Work\profile`"", "--window-size=600,$top",
        "--screenshot=`"$Work\sheet.png`"", ([Uri]"$Work\sheet.html").AbsoluteUri
    Start-Process $Edge -ArgumentList $edgeArgs -Wait -WindowStyle Hidden
    $sheet = New-Object Drawing.Bitmap "$Work\sheet.png"
    $pngs = @()
    $top = 0
    foreach ($s in $Sizes) {
        $part = $sheet.Clone((New-Object Drawing.Rectangle 0, $top, $s, $s), [Drawing.Imaging.PixelFormat]::Format32bppArgb)
        $m = New-Object IO.MemoryStream
        $part.Save($m, [Drawing.Imaging.ImageFormat]::Png)
        $part.Dispose()
        $pngs += , $m.ToArray()
        $top += $s
    }
    $sheet.Dispose()
    [IO.File]::WriteAllBytes("$Out\asprena.png", $pngs[-1])
    $ico = New-Object IO.MemoryStream
    $w = New-Object IO.BinaryWriter $ico
    $w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$Sizes.Count)
    $at = 6 + 16 * $Sizes.Count
    for ($i = 0; $i -lt $Sizes.Count; $i++) {
        $side = [byte]($Sizes[$i] % 256) # 0 stands for 256
        $w.Write($side); $w.Write($side); $w.Write([uint16]0)
        $w.Write([uint16]1); $w.Write([uint16]32)
        $w.Write([uint32]$pngs[$i].Length); $w.Write([uint32]$at)
        $at += $pngs[$i].Length
    }
    foreach ($p in $pngs) { $w.Write([byte[]]$p) }
    [IO.File]::WriteAllBytes("$Out\asprena.ico", $ico.ToArray())
} finally {
    Start-Sleep -Milliseconds 500
    Remove-Item -Recurse -Force $Work -ErrorAction SilentlyContinue
}
