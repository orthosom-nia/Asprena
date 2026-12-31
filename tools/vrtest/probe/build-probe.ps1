# Builds target\vrtest\probe\vrprobe.exe (test tool; see ..\README_ja.md).
$root = (Resolve-Path "$PSScriptRoot\..\..\..").Path
# The headers of the OpenVR SDK: OPENVR_HEADERS, or the openvr_sys crate if cargo has it.
$hdr = if ($env:OPENVR_HEADERS) { $env:OPENVR_HEADERS } else { (Get-ChildItem "$env:USERPROFILE\.cargo\registry\src\*\openvr_sys-*\openvr\headers" -Directory | Select-Object -First 1).FullName }
$vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -property installationPath
$env:PATH = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer;$env:PATH"
$out = "$root\target\vrtest\probe"
New-Item -ItemType Directory -Force $out | Out-Null
cmd /c "`"$vs\VC\Auxiliary\Build\vcvars64.bat`" >nul && cl /nologo /std:c++17 /O2 /EHsc /MT /I`"$hdr`" /Fo`"$out\\`" `"$PSScriptRoot\vrprobe.cpp`" /Fe`"$out\vrprobe.exe`""
if ($LASTEXITCODE -ne 0) { throw "probe build failed" }
