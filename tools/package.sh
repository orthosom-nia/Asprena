#!/usr/bin/env bash
# Package Asprena into dist/Asprena (and a zip).
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

TARGET="${ASPRENA_TARGET:-x86_64-pc-windows-gnu}"
PROFILE="${ASPRENA_BUILD_PROFILE:-release}"
# The version of the workspace (the first one in Cargo.toml).
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)"
[[ -n "$VERSION" ]] || { echo "error: no version in Cargo.toml" >&2; exit 1; }
BIN="$ROOT/target/$TARGET/$PROFILE/asprena.exe"
DIST="$ROOT/dist/Asprena"

if [[ ! -f "$BIN" ]]; then
  echo "error: $BIN not found; build first:" >&2
  echo "  cargo build -p asprena-app -p asprena-uac --release --locked --target $TARGET" >&2
  exit 1
fi
# UAC support is part of the release: no package without the helper.
UAC="$ROOT/target/$TARGET/$PROFILE/asprena-uac.exe"
if [[ ! -f "$UAC" ]]; then
  echo "error: $UAC not found; build it with -p asprena-uac" >&2
  exit 1
fi
# The plugins that come with Asprena (install.rs, SHIPPED_PLUGINS). Whether they run is the user's choice.
PLUGINS=(udp vrchat)
PLUGIN_BIN="$ROOT/target/$TARGET/release-plugin"
for name in "${PLUGINS[@]}"; do
  [[ -f "$PLUGIN_BIN/asprena_$name.dll" ]] || { echo "error: $PLUGIN_BIN/asprena_$name.dll not found; build it (docs/BUILD.md)" >&2; exit 1; }
done

# No path of the user's folder (it has their name).
if grep -qaF "$HOME/" "$BIN" "$UAC" "$PLUGIN_BIN"/asprena_{udp,vrchat}.dll; then
  echo "error: the exe contains $HOME; build with --remap-path-prefix (docs/BUILD.md)" >&2
  exit 1
fi

rm -rf "$DIST"
mkdir -p "$DIST"
cp "$BIN" "$DIST/asprena.exe"
cp -r "$ROOT/assets" "$DIST/assets"
for name in "${PLUGINS[@]}"; do
  mkdir -p "$DIST/shipped-plugins/$name"
  cp "$PLUGIN_BIN/asprena_$name.dll" "$ROOT/stdplugins/$name/plugin.toml" "$DIST/shipped-plugins/$name/"
done
mkdir -p "$DIST/runtime"
# Admin mode loads only this file, and only with this SHA-256 (THIRD_PARTY_NOTICES.md).
OPENVR="$ROOT/runtime/openvr_api.dll"
[[ -f "$OPENVR" ]] || { echo "$OPENVR is missing" >&2; exit 1; }
if [[ "$(sha256sum "$OPENVR" | cut -d' ' -f1)" != "bab8ac6ef64e68a9ca53315b0014d131088584b2efdfa6db511d67ec03cfcb4a" ]]; then
  echo "$OPENVR is not the OpenVR SDK v2.15.6 file listed in THIRD_PARTY_NOTICES.md" >&2
  exit 1
fi
cp "$OPENVR" "$DIST/runtime/"
# Only the docs meant for users and plugin authors (not the internal notes).
mkdir -p "$DIST/docs"
cp "$ROOT/docs/USAGE.md" "$ROOT/docs/PLUGIN_API.md" "$ROOT/docs/PLUGIN_AI.md" "$ROOT/docs/asprena_plugin.h" "$ROOT"/docs/*.png "$DIST/docs/"
# The UAC helper (installed by Asprena with admin mode, see uac/README.txt).
mkdir -p "$DIST/uac"
cp "$UAC" "$ROOT/crates/asprena-uac/README.txt" "$DIST/uac/"
cp "$ROOT/README.md" "$ROOT/THIRD_PARTY_NOTICES.md" "$ROOT/LICENSE" "$ROOT/LICENSE-EXCEPTIONS.md" "$ROOT/LICENSE-MIT" "$DIST/"
mkdir -p "$DIST/licenses"
cp "$ROOT/licenses/"* "$DIST/licenses/"
cat > "$DIST/VERSION.txt" <<VER
Asprena $VERSION
Commit $(git -C "$ROOT" log -1 --format='%H %cI' 2>/dev/null || echo unknown)
Target $TARGET
VER
# Keep a portable option, but default to per-user config.
: > "$DIST/asprena.portable.example"

python3 "$ROOT/tools/zip.py" "$DIST" "$ROOT/dist/Asprena-$VERSION-windows-x64.zip"
( cd "$ROOT/dist" && sha256sum "Asprena-$VERSION-windows-x64.zip" > "Asprena-$VERSION-windows-x64.zip.sha256" )
echo "packaged: $DIST"
echo "zip:      $ROOT/dist/Asprena-$VERSION-windows-x64.zip"
