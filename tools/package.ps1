# Package Asprena into dist\Asprena (and a zip).
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
Set-Location $Root
$Profile = if ($env:ASPRENA_BUILD_PROFILE) { $env:ASPRENA_BUILD_PROFILE } else { "release" }
# The version of the workspace (the first one in Cargo.toml).
$Version = [regex]::Match([IO.File]::ReadAllText((Join-Path $Root "Cargo.toml")), '(?m)^version = "([^"]+)"').Groups[1].Value
if (-not $Version) { throw "no version in Cargo.toml" }
$Bin = Join-Path $Root "target\$Profile\asprena.exe"
$Dist = Join-Path $Root "dist\Asprena"
if (-not (Test-Path $Bin)) { throw "$Bin not found. Build it first (docs\BUILD.md)." }
# UAC support is part of the release: no package without the helper.
$Uac = Join-Path $Root "target\$Profile\asprena-uac.exe"
if (-not (Test-Path $Uac)) { throw "$Uac not found. Build it first (docs\BUILD.md)." }
# The plugins that come with Asprena (install.rs, SHIPPED_PLUGINS). Whether they run is the user's choice.
$Plugins = "udp", "vrchat"
$PluginDlls = $Plugins | ForEach-Object { Join-Path $Root "target\release-plugin\asprena_$_.dll" }
foreach ($Dll in $PluginDlls) { if (-not (Test-Path $Dll)) { throw "$Dll not found. Build it first (docs\BUILD.md)." } }
# This version, and not a build that takes updates from a test server or with a test key.
$Says = & $Bin --version | Out-String
if ($Says.Trim() -ne "Asprena $Version") { throw "$Bin says '$($Says.Trim())', not 'Asprena $Version'. Build it again without ASPRENA_TEST_UPDATE_*." }
# No path of the user's folder (it has their name), in 8-bit or 16-bit letters.
$Latin = [Text.Encoding]::GetEncoding(28591)
foreach ($File in @($Bin, $Uac) + $PluginDlls) {
  $Text = $Latin.GetString([IO.File]::ReadAllBytes($File))
  foreach ($Path in $env:USERPROFILE, $env:USERPROFILE.Replace("\", "/")) {
    foreach ($Encoding in [Text.Encoding]::UTF8, [Text.Encoding]::Unicode) {
      if ($Text.IndexOf($Latin.GetString($Encoding.GetBytes($Path)), [StringComparison]::OrdinalIgnoreCase) -ge 0) {
        throw "$File contains $Path. Build it with --remap-path-prefix (docs\BUILD.md)."
      }
    }
  }
}
if (Test-Path $Dist) { Remove-Item -Recurse -Force $Dist }
New-Item -ItemType Directory -Force -Path $Dist | Out-Null
Copy-Item $Bin (Join-Path $Dist "asprena.exe")
Copy-Item -Recurse (Join-Path $Root "assets") (Join-Path $Dist "assets")
foreach ($Name in $Plugins) {
  $To = Join-Path $Dist "shipped-plugins\$Name"
  New-Item -ItemType Directory -Force -Path $To | Out-Null
  Copy-Item (Join-Path $Root "target\release-plugin\asprena_$Name.dll"), (Join-Path $Root "stdplugins\$Name\plugin.toml") $To
}
New-Item -ItemType Directory -Force -Path (Join-Path $Dist "runtime") | Out-Null
# Admin mode loads only this file, and only with this SHA-256 (THIRD_PARTY_NOTICES.md).
$OpenVr = Join-Path $Root "runtime\openvr_api.dll"
if (-not (Test-Path $OpenVr)) { throw "$OpenVr is missing" }
if ((Get-FileHash $OpenVr -Algorithm SHA256).Hash -ne "BAB8AC6EF64E68A9CA53315B0014D131088584B2EFDFA6DB511D67EC03CFCB4A") {
  throw "$OpenVr is not the OpenVR SDK v2.15.6 file listed in THIRD_PARTY_NOTICES.md"
}
Copy-Item $OpenVr (Join-Path $Dist "runtime")
# Only the docs meant for users and plugin authors (not the internal notes).
$DocsDir = Join-Path $Dist "docs"
New-Item -ItemType Directory -Force -Path $DocsDir | Out-Null
$Docs = @("USAGE.md", "PLUGIN_API.md", "PLUGIN_AI.md", "asprena_plugin.h") | ForEach-Object { Join-Path $Root "docs\$_" }
Copy-Item $Docs $DocsDir
Copy-Item (Join-Path $Root "docs\*.png") $DocsDir
Copy-Item (Join-Path $Root "README.md"),(Join-Path $Root "THIRD_PARTY_NOTICES.md"),(Join-Path $Root "LICENSE"),(Join-Path $Root "LICENSE-EXCEPTIONS.md"),(Join-Path $Root "LICENSE-MIT") $Dist
# The UAC helper (installed by Asprena with admin mode, see uac\README.txt).
$UacDir = Join-Path $Dist "uac"
New-Item -ItemType Directory -Force -Path $UacDir | Out-Null
Copy-Item $Uac, (Join-Path $Root "crates\asprena-uac\README.txt") $UacDir
New-Item -ItemType Directory -Force -Path (Join-Path $Dist "licenses") | Out-Null
Copy-Item (Join-Path $Root "licenses\*") (Join-Path $Dist "licenses")
# The commit, not the build time, so two builds of one commit say the same.
$Commit = (git -C $Root log -1 --format="%H %cI" 2>$null)
if (-not $Commit) { $Commit = "unknown" }
@(
  "Asprena $Version",
  "Commit $Commit",
  "Target windows-x64"
) | Set-Content (Join-Path $Dist "VERSION.txt")
New-Item -ItemType File -Force -Path (Join-Path $Dist "asprena.portable.example") | Out-Null
$Zip = Join-Path $Root "dist\Asprena-$Version-windows-x64.zip"
if (Test-Path $Zip) { Remove-Item $Zip }
Compress-Archive -Path $Dist -DestinationPath $Zip
(Get-FileHash $Zip -Algorithm SHA256).Hash | Set-Content "$Zip.sha256"
Write-Host "packaged: $Dist"
Write-Host "zip:      $Zip"
