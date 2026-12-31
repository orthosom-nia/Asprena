# テスト用の SteamVR

ヘッドセットなしで、SteamVR を使う部分を試すための道具です。製品には入りません。

- 設定とログは `target\vrtest\` に分かれるので、普段の SteamVR の設定は変わりません。
- ヘッドセットの代わりは、SteamVR の null ドライバーです（小さなウィンドウが出ます）。
- コントローラーの代わりは、自作のドライバー `asprena_test` です。Oculus Touch として動きます。
- 普段の VR が動いている時は起動しません。止める時も、自分で起動した物だけを止めます。

## 準備

OpenVR SDK（`runtime/openvr_api.dll` と同じ版）の `openvr.h` と `openvr_driver.h` が要ります。`headers` フォルダの場所を、環境変数 `OPENVR_HEADERS` に入れます。

```powershell
.\tools\vrtest\driver\build-driver.ps1
.\tools\vrtest\probe\build-probe.ps1
```

## まとめて試す

```powershell
cargo build --release -p asprena-app -p asprena-example-web
.\tools\vrtest\run-app-vr-test.ps1
```

Asprena とプラグインを動かし、画面が出るか、レーザーとボタンが届くかを調べます。

## 自分で動かす

```powershell
. .\tools\vrtest\start-testvr.ps1    # 始める（先頭のドットで、環境変数を残す）
.\tools\vrtest\stop-testvr.ps1       # 止める
```

コントローラーは、`127.0.0.1:47800` に UDP で 1 行ずつ送って動かします。返事は `ok` か `err 理由` です。

```
pose   right 0.3 1.2 -0.4  1 0 0 0     位置（m）と回転（四元数 w x y z）
button right trigger 1                 trigger grip a b x y system joystick
value  right trigger 0.5
axis   right joystick 0 0.8
connect left 0
ping                                   返事は pong
```

`target\vrtest\probe\vrprobe.exe` で、SteamVR から見えている物を確かめられます。

```
vrprobe.exe <openvr_api.dll> [actions.json] [フレーム数]    機器の位置と、ボタンの状態
vrprobe.exe <openvr_api.dll> --overlay <キー>              オーバーレイの状態と、絵の大きさ
```
