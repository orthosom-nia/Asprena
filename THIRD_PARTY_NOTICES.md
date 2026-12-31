# Third-party notices

Asprena is licensed under the GNU GPL v3 (see `LICENSE` and
`LICENSE-EXCEPTIONS.md`). It depends on the following
open-source projects and runtime components.

## Runtime components shipped with the app

### OpenVR API (`runtime/openvr_api.dll`)

Copyright (c) 2015, Valve Corporation. All rights reserved.
Licensed under the BSD-3-Clause license. The full text is in
[`licenses/OpenVR.txt`](licenses/OpenVR.txt). The DLL is normally installed by
SteamVR; Asprena loads it dynamically and does not modify it.

The copy in `runtime/` is `bin/win64/openvr_api.dll` from the OpenVR SDK release
v2.15.6 (<https://github.com/ValveSoftware/openvr>, the version Asprena's
bindings are generated from), signed by Valve Corp., SHA-256
`BAB8AC6EF64E68A9CA53315B0014D131088584B2EFDFA6DB511D67EC03CFCB4A`.

### Web page test plugin (`tests/plugins/web`, not shipped)

Links the Microsoft Edge WebView2 SDK loader (`WebView2LoaderStatic.lib`),
Copyright (C) Microsoft Corporation, under a BSD-style license; the full text is
in [`licenses/WebView2.txt`](licenses/WebView2.txt). Bindings: `webview2-com`
(MIT). The WebView2 runtime itself is part of Windows and is not shipped.

### Project-original assets

`assets/icons/asprena.{png,ico}`, `assets/icons/splash.png`, `assets/sounds/*.wav`, and all UI artwork are
original works made for this project, under Asprena's license except for the icon,
which is not licensed (`LICENSE-EXCEPTIONS.md`). The icon is
drawn from `tools/icon/asprena.svg` and `tools/icon/asprena-small.svg` by
`tools/make-icon.ps1`, the splash with `tools/icon/name.svg` by `tools/make-splash.ps1`; the sounds are synthesized by `tools/gen-sounds.py` and
contain no third-party samples.

## Rust crates

`asprena.exe`, `asprena-uac.exe` and the plugins that come with them are built from Rust crates published on
crates.io under permissive licences (mostly MIT OR Apache-2.0; also ISC, Zlib,
BSD and Unicode-3.0). The full list of crates in the shipped binaries, with each
licence text and copyright notice, is in
[`licenses/THIRD_PARTY_RUST.txt`](licenses/THIRD_PARTY_RUST.txt). It is generated
from `Cargo.lock` by `tools/gen-notices.py` (cargo-about).

## OpenVR action manifest

`assets/actions/actions.json` and the default binding files were written for
Asprena from the public OpenVR action-manifest format.

## Trademarks

SteamVR, Steam, Valve Index, Meta Quest, Oculus, Pico, VRChat, XSOverlay and Discord are trademarks of their
respective owners. Asprena is not affiliated with or endorsed by any of them.
