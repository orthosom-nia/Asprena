# Builds the test driver into target\vrtest\drivers\asprena_test (SteamVR driver folder layout).
$ErrorActionPreference = 'Continue'
$root = (Resolve-Path "$PSScriptRoot\..\..\..").Path
$out = "$root\target\vrtest\drivers\asprena_test"
$bin = "$out\bin\win64"
New-Item -ItemType Directory -Force $bin, "$out\resources\settings" | Out-Null

# The headers of the OpenVR SDK: OPENVR_HEADERS, or the openvr_sys crate if cargo has it.
$hdr = if ($env:OPENVR_HEADERS) { Get-Item $env:OPENVR_HEADERS } else { Get-ChildItem "$env:USERPROFILE\.cargo\registry\src\*\openvr_sys-*\openvr\headers" -Directory | Select-Object -First 1 }
if (-not $hdr) { throw "openvr_driver.h not found (openvr_sys crate not in the cargo registry)" }

$vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -property installationPath
$vcvars = "$vs\VC\Auxiliary\Build\vcvars64.bat"
$env:PATH = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer;$env:PATH"
$src = "$PSScriptRoot\driver_asprena_test.cpp"
$obj = "$root\target\vrtest\driver_obj"
New-Item -ItemType Directory -Force $obj | Out-Null

cmd /c "`"$vcvars`" >nul && cl /nologo /std:c++17 /O2 /EHsc /MT /W3 /I`"$($hdr.FullName)`" /Fo`"$obj\\`" /LD `"$src`" /Fe`"$bin\driver_asprena_test.dll`" /link /NOLOGO"
if ($LASTEXITCODE -ne 0) { throw "driver build failed" }

Copy-Item "$PSScriptRoot\driver.vrdrivermanifest" $out -Force
Copy-Item "$PSScriptRoot\default.vrsettings" "$out\resources\settings\default.vrsettings" -Force
"built $out"
