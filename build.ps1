$ErrorActionPreference = "Stop"
Set-Location (Split-Path -Parent $MyInvocation.MyCommand.Path)
cargo test -p asprena-core --locked
if ($LASTEXITCODE -ne 0) { throw "tests failed" }
# The sources of the crates are in the user folder, and panics name their files: "~" in
# the exe instead of the user's name (tools\package.ps1 checks it).
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE=~"
try {
  cargo build -p asprena-app -p asprena-uac --release --locked
  if ($LASTEXITCODE -eq 0) { cargo build -p asprena-udp -p asprena-vrchat --profile release-plugin --locked }
} finally { $env:CARGO_ENCODED_RUSTFLAGS = $null }
if ($LASTEXITCODE -ne 0) { throw "build failed" }
.\tools\package.ps1
