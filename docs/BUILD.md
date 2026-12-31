# ビルド

## Windows

必要な物:

- Rust 1.88 以降（`rustup default stable-msvc`）
- Visual Studio Build Tools 2022 の「C++ によるデスクトップ開発」

```powershell
.\build.ps1
```

試験・ビルド・パッケージ作りまで行い、`dist\Asprena\` と `dist\Asprena-<版>-windows-x64.zip`（と SHA-256）を作ります。`dist\Asprena\` は毎回作り直されます。

公開する版は `.\build.ps1 -Release` で作ります。本体の試験と、ヘッドセットなしの SteamVR での試験（[`tools/vrtest`](../tools/vrtest/README_ja.md)）も通らないと、zip を作りません。SteamVR を終えてから動かします。

試すだけなら、次で足ります。

```powershell
cargo build -p asprena-app -p asprena-uac --release --locked
```

exe には、ビルドした人のユーザーフォルダのパスが入ることがあります。`build.ps1` は `--remap-path-prefix` で消していて、`tools\package.ps1` は、残っていると止まります。

## Linux から Windows 向けに

```bash
sudo apt install gcc-mingw-w64-x86-64 g++-mingw-w64-x86-64 binutils-mingw-w64-x86-64
rustup target add x86_64-pc-windows-gnu

export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
export CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc
export AR_x86_64_pc_windows_gnu=x86_64-w64-mingw32-ar
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=~"

./build.sh
```

## 試験

```powershell
cargo test -p asprena-core -p asprena-gui --locked   # Linux でも動く
.\tools\build-test-plugins.ps1                       # 次の試験が使うプラグイン（Visual Studio が要る）
cargo test -p asprena-app --locked                   # Windows だけ
.\target\release\asprena.exe --smoke-test --no-vr    # 起動して 90 フレーム描き、終わる
```

どれも、SteamVR とヘッドセットは要りません。SteamVR を使う部分は [`tools/vrtest`](../tools/vrtest/README_ja.md) で試せます。

## 画面を絵で見る

GPU なしで画面を描き、PNG にします（Windows だけ）。

```powershell
cargo run -p asprena-app --example vr_screens             # docs\ の写真を作り直す
cargo run -p asprena-app --example screens                # 全部の画面を target\screens\ に
cargo run -p asprena-app --example screens -- keyboard    # 名前の一部で絞る
```

## 変える時の注意

- **シェーダー**（`crates/asprena-app/shaders/*.hlsl`）を変えたら、Windows で `tools\compile-shaders.ps1` を実行し、`shaders/bin` も一緒にコミットします。忘れると、ビルドが止まります。
- **`runtime/openvr_api.dll`** は、[`THIRD_PARTY_NOTICES.md`](../THIRD_PARTY_NOTICES.md) にある SHA-256 の物だけが使えます。
- **依存する crate** を変えたら、`tools/gen-notices.py` で `licenses/THIRD_PARTY_RUST.txt` を作り直します（cargo-about が要る）。
