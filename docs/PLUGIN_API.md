# プラグインの作り方

プラグインは、`plugin.toml` と DLL を入れたフォルダです。Asprena が DLL を読み込み、C の関数表でやりとりします（ABI 版 2）。

> **実験的な機能です。** 1.0 までは ABI が変わることがあり、その時はプラグインの作り直しが要ります。

- ヘッダー: [`asprena_plugin.h`](asprena_plugin.h)
- Rust の SDK: `crates/asprena-plugin`
- AI に作ってもらう時: [`PLUGIN_AI.md`](PLUGIN_AI.md) を渡して、作りたい物を伝えます

ヘッダー・SDK・`PLUGIN_AI.md` のコードは MIT ライセンスです。プラグインには好きなライセンスを付けられます。

## 始め方

1. `%APPDATA%\Asprena\plugins\` にフォルダを作り、`plugin.toml` と DLL を入れます。
2. 設定 → プラグイン で「プラグインを再読み込み」を押し、「許可する」を押します。
3. ログは、同じ画面の「詳細」に出ます。

作り直して DLL が変わると、もう一度許可が要ります。

### plugin.toml

```toml
id = "dev.example.clock"      # ほかと重ならない名前
name = "時計"
version = "0.1.0"
abi = 2                       # 使った ABI の版
dll = "clock.dll"             # このフォルダの中の .dll の名前だけ
input_send = false            # キーや文字を送るなら true
layout = false                # 画面の配置を決めるプラグインなら true

# 設定画面に出す設定。いくつでも書ける。
[[setting]]
key = "style"                 # setting_get で読む時の名前
label = "表示の形"
label_en = "Display style"    # 任意。label_ja もある
kind = "choice"               # text / number / integer / bool / choice / color（"#rrggbb"）
default = "digital"           # プラグインの中の初期値と同じにする
choices = ["digital", "analog"]
choice_labels = ["数字", "針"] # 任意。choice_labels_ja / choice_labels_en もある
# min = 0
# max = 1                     # number / integer で両方あれば、スライダーになる
# step = 0.05
# unit = "%"
# description = "…"           # 設定の下に出す説明
# live = true                 # 動いたまま読み直すなら true。ないと、変えた時に読み込み直される
```

設定の値は文字列で、`config.toml` の隣の `plugin-settings\<id>.toml` に保存されます。

### 入口

```c
const AspPlugin* asprena_plugin_entry(const AspHost* host, uint32_t abi_version);
```

版が合わなければ NULL を返します。返した表は、DLL が外されるまで有効にしておきます。

## 守ること

- **落ちないこと。** 同じプロセスで動くので、プラグインが落ちると Asprena も落ちます。落ちそうな物は、別のプロセスに分けます。Rust では `panic = "unwind"` で作ります。
- **すぐ戻ること。** 戻るまで描画も止まります。250 ms を超えると、ログに出ます。重い処理は自分のスレッドで行い、結果を `post` で渡します。
- **ホストの関数は、主スレッドから呼ぶこと。** 別のスレッドから呼べるのは `post` と `time_seconds` だけです。ほかは断られます。
- **`stop` では、自分のスレッドを全部終わらせてから戻ること。** すぐ後に DLL が外されます。`stop` の後の `post` は UNAVAILABLE を返し、残った仕事は捨てられます。`start` が `ASP_OK` 以外を返した時、`stop` は呼ばれません。
- **新しい関数を使う前に、`ASP_HOST_HAS` で有無を確かめること。** 古い Asprena にはないことがあります。

文字列（`AspStr`）は UTF-8 のポインタと長さで、16 MiB までです。ホストは写して持つので、呼び出しの後に捨てて構いません。ホストが書き込む文字列は NUL で終わらないので、返ってきた長さを使います。

## ホストの関数（AspHost）

引数と細かい決まりは、[`asprena_plugin.h`](asprena_plugin.h) の注釈にあります。

| 分類 | 関数 | 内容 |
|---|---|---|
| 基本 | `log`, `post`, `time_seconds` | ログ、主スレッドへ仕事を渡す、時刻 |
| 設定 | `setting_get`, `setting_set` | このプラグインの設定を読む・書く。`host.*` は下の表 |
| | `settings_open` | Asprena の設定画面を目の前に出す |
| 動作 | `action_register` | ボタンで動かす「動作」を登録する。割り当てはユーザーが変えられる |
| 自分の画面 | `overlay_create`, `overlay_destroy`, `overlay_show` | 作る、消す、出す・隠す |
| | `overlay_set_pixels` | アルファを掛けた RGBA8 の画像で描く（左上から、行の間隔はバイト数で指定） |
| | `overlay_get_d3d11_device`, `overlay_set_d3d11_texture` | D3D11 の画像で描く |
| | `overlay_request_placement`, `overlay_get_placement`, `overlay_set_grabbable` | 置き場所と幅の希望、今の場所、掴めるようにする |
| デスクトップ | `desktop_list_monitors`, `desktop_list_windows`, `desktop_window_title` | モニターとウィンドウの一覧、題名 |
| | `desktop_open_panel`, `desktop_open_window`, `desktop_close_panel` | パネルで開く・閉じる。開いたパネルは保存されない |
| | `desktop_open_window_input` | 開いたパネルへの操作を、マウスの代わりに `panel_pointer` で受け取る |
| | `desktop_crop_panel`, `desktop_lock_panel`, `desktop_toggle_panels` | 自分が開いたパネルの切り抜き・ロック、全部の表示切替 |
| | `desktop_set_filter` | パネルの画像を加工する役になる。同時に 1 つだけで、使用中なら BUSY |
| 入力 | `input_send_text`, `input_send_key`, `input_send_scan` | 文字やキーを送る。`input_send = true` が要る |
| VR | `vr_get_pose`, `vr_get_battery` | 頭と手の位置、コントローラーのバッテリー（0〜1） |
| 通知・音（版 2） | `notify`, `sound_play` | 通知を出す、音を鳴らす。音量はユーザーの設定に従う |
| キーボード（版 2） | `keyboard_show` | キーボードを出す・しまう。文字は VR のゲームに届く |
| 中のプラグイン（版 2） | `hosted_set`, `hosted_state`, `hosted_log` | [中のプラグイン](#中のプラグイン版-2) |

`setting_get` で読める、Asprena の状態です。決まっていない時は UNAVAILABLE が返ります。

| 名前 | 値 |
|---|---|
| `host.view`, `host.wrist` | 視線と手首の姿勢（`x y z qx qy qz qw`） |
| `host.hidden` | 全部を隠しているか（`true` / `false`） |
| `host.theme`, `host.accent` | `dark` / `light`、`#rrggbb` |
| `host.language` | `ja` / `en` |

**D3D11**: デバイスは借り物なので、Release しません。即時コンテキストは、主スレッドで呼ばれている間だけ使います。渡す画像は、そのデバイスで作った、サンプル数 1、`SHADER_RESOURCE` 付き、幅と高さが 1〜8192 の物です。

**通知**: 1 秒に 10 件までで、超えると BUSY が返ります。題は 256 文字、本文は 4000 文字、差出人は 64 文字で切られます。`icon_file` は、プラグインのフォルダの中の相対パスで、8 MiB・4096 ピクセル四方までです。

## プラグインの関数（AspPlugin）

使わない物は NULL にできます。

| 関数 | 呼ばれる時 |
|---|---|
| `start`, `stop` | 読み込んだ後、外す前 |
| `frame` | 毎フレーム |
| `action` | 登録した動作のボタンが押された・離された |
| `pointer` | 自分の画面が指された・押された・離された・スクロールされた |
| `panel_pointer` | `desktop_open_window_input` で開いたパネルへの操作。`u`・`v` はウィンドウ全体で 0〜1 |
| `layout` | 配置のプラグインに選ばれている時。全部の画面の希望を受け取り、位置を返す |
| `filter` | 加工の役の時。パネルの新しい画像 `src` を `dst` に描く。どちらもホストの物で、戻った後は使わず、Release もしない |
| `hosted_changed`（版 2） | 中のプラグインの設定・再起動・承認が押された |

## 中のプラグイン（版 2）

ほかの形式のプラグインを動かすプラグインが、中の 1 つずつを設定画面に並べるための口です。

- `hosted_set` には、`plugin.toml` から `abi` と `dll` を除いた形の TOML を渡します（`id`・`name`・`version`・`author`・`description`・`[[setting]]`）。同じ id で送り直すと書き換わり、ほかのプラグインの id なら BUSY が返ります。
- 入・切と設定は、動かす側のプラグインの設定に `<id>.enabled`（初めは `false`）と `<id>.<key>` で入ります。変わると `hosted_changed` に `ASP_HOSTED_SETTINGS` が届きます。
- 再起動のボタンは `ASP_HOSTED_RESTART` で届きます。
- `approval = "unapproved"` か `"changed"` を入れると、未承認と出て、承認のボタンが付きます。押されると `ASP_HOSTED_APPROVE` が届きます。承認そのものは、動かす側が行います。
- `hosted_state` と `hosted_log` で、動いているか・エラー・ログを出します。
- 動かす側が止まると、中のプラグインも一覧から消えます。

## 読み込みと安全

プラグインは Asprena と同じ権限で動きます（管理者モードでは管理者）。隔離はされません。

探す場所は、`asprena.exe` の隣の `shipped-plugins` と `plugins`、それから `%APPDATA%\Asprena\plugins` です（`asprena.portable` がある時は、隣の `plugins`）。名前が `_` や `.` で始まるフォルダと、`abi` のない `plugin.toml` は読み飛ばします。

| | 通常モード | 管理者モード |
|---|---|---|
| ユーザーが足した物 | 設定画面で許可した時の写しから動く | UAC で承認した時の写しから動く |
| `asprena.exe` の隣の物 | そのまま動く | Program Files の中なら、そのまま動く |
| 写しの場所 | `config.toml` の隣の `approved-plugins\<id>\files` | `C:\Program Files\Asprena\approved-plugins\<id>\files` |

通常モードの許可は、フォルダの SHA-256 と一緒に `config.toml` の隣の `plugin-approvals.toml` に残ります。元のフォルダか写しのファイルが変わると、もう一度許可が要ります。依存する DLL は、プラグインのフォルダと System32 からだけ探します。

作る時に気をつけること:

- DLL は元のフォルダではなく、写しから動きます。自分のフォルダは読むだけにし、その外を相対パスで見ないでください。保存する物は `%LOCALAPPDATA%\<プラグインの id>\` に置きます。
- 管理者モードで、承認されたフォルダの外からコードを読み込む時は、管理者だけが書ける場所に置くか、読み込む直前に署名かハッシュを確かめてください。
- 配る前に、通常モードと管理者モードの両方で試してください。

## 互換

- 表の先頭に `size` があります。同じ版の中では、表の末尾に足すだけです。
- 並びを変える時と消す時は、版を上げます。今の Asprena は、版 1 と 2 を読み込みます。
