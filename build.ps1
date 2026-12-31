# -Release: for a version to publish. Also runs the app's tests and the test in the isolated
# SteamVR (tools\vrtest), and makes no zip unless all of them pass.
param([switch]$Release)
$ErrorActionPreference = "Stop"
Set-Location (Split-Path -Parent $MyInvocation.MyCommand.Path)
cargo test -p asprena-core -p asprena-gui --locked
if ($LASTEXITCODE -ne 0) { throw "tests failed" }
if ($Release) {
  .\tools\build-test-plugins.ps1
  cargo test -p asprena-app -p asprena-uac --locked
  if ($LASTEXITCODE -ne 0) { throw "app tests failed" }
}
# The sources of the crates are in the user folder, and panics name their files: "~" in
# the exe instead of the user's name (tools\package.ps1 checks it).
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE=~"
try {
  cargo build -p asprena-app -p asprena-uac --release --locked
  if ($LASTEXITCODE -eq 0) { cargo build -p asprena-udp -p asprena-vrchat --profile release-plugin --locked }
  if ($Release -and $LASTEXITCODE -eq 0) { cargo build -p asprena-example-web --release --locked }
} finally { $env:CARGO_ENCODED_RUSTFLAGS = $null }
if ($LASTEXITCODE -ne 0) { throw "build failed" }
if ($Release) {
  .\tools\vrtest\run-app-vr-test.ps1
  if ($LASTEXITCODE -ne 0) { throw "the SteamVR test failed" }
}
.\tools\package.ps1
