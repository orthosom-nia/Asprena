#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT"
TARGET="${ASPRENA_TARGET:-x86_64-pc-windows-gnu}"

cargo test -p asprena-core --locked
if [[ "$TARGET" == "x86_64-pc-windows-gnu" ]]; then
  rustup target add x86_64-pc-windows-gnu >/dev/null 2>&1 || true
fi
cargo build -p asprena-app -p asprena-uac --release --locked --target "$TARGET"
cargo build -p asprena-udp -p asprena-vrchat --profile release-plugin --locked --target "$TARGET"
ASPRENA_TARGET="$TARGET" ./tools/package.sh
