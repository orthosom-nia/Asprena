# AI に Asprena のプラグインを作ってもらう

## 使う人へ

PC の中でファイルを作り、コマンドを動かせる AI（コーディング用の AI エージェント）に、次のように頼みます。

> https://raw.githubusercontent.com/orthosom-nia/Asprena/main/docs/PLUGIN_AI.md を読んで、Asprena のプラグインを作って。作りたい物: （例: ポモドーロタイマーを手首の横に出す）

できたら、設定 → プラグイン で「プラグインを再読み込み」→「許可する」を押します。プラグインは、PC の普通のアプリと同じことができます。何をする物か、何と通信するかを、許可の前に AI に聞いてください。

ここから下は、AI への説明です。

---

## AI へ

あなたは、SteamVR のオーバーレイアプリ Asprena のプラグイン（Windows の DLL）を Rust で作ります。使う人はコードを読まないつもりで、動く所まで進めてください。

### 進め方

1. 作りたい物を確かめる。はっきりしない時だけ、見た目・置き場所・操作を短く聞く。下の「できないこと」に当たれば、先に伝えて代わりの案を出す。
2. 道具を確かめる。`rustc --version` が 1.88 以降で、Visual Studio Build Tools の「C++ によるデスクトップ開発」が要る。なければ、入れてよいか聞く。
3. 新しいフォルダに、下の骨組みからプロジェクトを作る。Asprena のリポジトリの中には作らない。
4. `cargo build --release` を通す。計算や読み取りの部分には、テストを書く。
5. `%APPDATA%\Asprena\plugins\<名前>\` に、`plugin.toml` と DLL だけを置く。
6. 使う人に頼む: 設定 → プラグイン で「プラグインを再読み込み」→「許可する」（管理者モードでは UAC で承認）。ファイルを変えるたびに、もう一度要る。
7. 動かない時は、`%LOCALAPPDATA%\Asprena\logs\` の新しいログで、プラグインの id を探す。同じ物は、設定 → プラグイン の「詳細」にも出る。

DLL を上書きできない時は、動いている最中です。設定 → プラグイン でオフにしてもらってから、置き直します。

最後に、使う人に伝えること: 何をするか、操作のしかた、読む物・書く物・通信先、VR で確かめていないこと。

### 調べる所

想像で関数を書かず、次を見てください。

- [PLUGIN_API.md](https://raw.githubusercontent.com/orthosom-nia/Asprena/main/docs/PLUGIN_API.md): 決まり、`plugin.toml` の全項目、関数の一覧
- [SDK の lib.rs](https://raw.githubusercontent.com/orthosom-nia/Asprena/main/crates/asprena-plugin/src/lib.rs): Rust で使う関数の正確な形（`Host`・`Plugin`・`Placement`）
- [asprena_plugin.h](https://raw.githubusercontent.com/orthosom-nia/Asprena/main/docs/asprena_plugin.h): 細かい決まり
- 短い実物: [udp](https://github.com/orthosom-nia/Asprena/tree/main/stdplugins/udp)（通信を受けて通知を出す）、[vrchat](https://github.com/orthosom-nia/Asprena/tree/main/stdplugins/vrchat)（ログを読んで通知を出す）。この 2 つは GPL なので、写さず参考にする。

### 守ること

- **許可は使う人がする。** `plugin-approvals.toml` などの Asprena の設定ファイルを書き換えて、許可を通さない。
- **`frame` などの中で待たない。** 戻るまで VR の描画も止まる。通信・重い計算・大きなファイルは自分のスレッドで行い、結果は `std::sync::mpsc` で渡して `frame` で `try_recv` する。
- **`Host` の関数は、自分のスレッドから呼ばない。** `Plugin` の関数の中だけで呼ぶ。
- **`stop` で、自分のスレッドを全部終わらせて `join` する。** すぐ後に DLL が外される。長く待つ処理には、時間切れを付ける。
- **毎フレーム描かない。** 中身が変わった時だけ `set_pixels` を呼ぶ。ファイルなどを見に行く間隔も空ける（`host.time()` で 1 秒ごとなど）。
- **`panic = "abort"` にしない。** パニックで Asprena ごと落ちる。
- **プラグインのフォルダに書き込まない。** 中身が変わると、許可が外れる。小さな値は `host.set_setting`、ほかは `%LOCALAPPDATA%\<プラグインの id>\` へ。
- **キーや文字を送る時だけ** `input_send = true` を書き、使う人に理由を伝える。
- パスワードや API キーを、コードやログに書かない。

### 作り方の目安

- 知らせるだけなら、画面を作らず `host.notify` を使う。1 秒に 10 件まで。
- 長さはメートル。前は -Z、上は +Y。目の前に置くなら `host.view()` から 0.8 m ほど先、幅 0.3〜0.5 m。
- 手首の横に置くなら `Anchor::LeftHand` と `asprena_plugin::wrist`。`menu_pose` が手首メニューの位置で、重ならないようにずらす。`looking` で、見ている時だけ出せる。
- 掴んで動かせるのは、`Anchor::Space` に置いて `set_grabbable` した画面だけ。
- 画面を押された時は `pointer` に届く。`u`・`v` は左上から 0〜1。
- ボタンの割り当ては、使う人が 設定 → 入力 の「プラグインの動作」で決める。初期値を付けるなら `"right/b/double"` の形。左 X の 2 回押しと、トリガー・グリップは使えない。
- 設定は `[[setting]]` に書けば、設定画面に出る。変えると、プラグインが読み込み直される。

### できないこと

- VRChat などのゲームの中身を変える・読む（ゲームが書くログを読むことはできる）
- ほかの人に見せる（見えるのは、使っている本人だけ）
- 奥行きのある 3D の物を出す（出せるのは平らな画面だけ）

### 骨組み

目の前に時計を出し、掴んで動かせるプラグインです。これを作りたい物に書き換えます。`id`・`name`・DLL の名前も変えてください。

`Cargo.toml`（`tag` は、使っている Asprena の版。設定 → このアプリについて に出る。DLL の名前は、`name` の `-` を `_` にした物）

```toml
[package]
name = "my-plugin"
version = "0.1.0"
edition = "2021"

[lib]
crate-type = ["cdylib"]

[dependencies]
asprena-plugin = { git = "https://github.com/orthosom-nia/Asprena", tag = "v0.1.0-beta.2" }
ab_glyph = "0.2"
```

`plugin.toml`

```toml
id = "dev.example.my-plugin"
name = "時計"
version = "0.1.0"
abi = 2
dll = "my_plugin.dll"

[[setting]]
key = "seconds"
label = "秒も出す"
label_en = "Show seconds"
kind = "bool"
default = "true"
```

`src/lib.rs`

```rust
use ab_glyph::{point, Font, FontVec, PxScale, ScaleFont};
use asprena_plugin::{Action, Anchor, Host, Placement, Plugin, Pose, Quat, Screen, Vec3};

const W: u32 = 512;
const H: u32 = 160;

struct MyPlugin {
    host: Host,
    screen: Screen,
    toggle: Option<Action>,
    font: FontVec,
    seconds: bool,
    visible: bool,
    placed: bool,
    drawn: String,
}

impl Plugin for MyPlugin {
    fn start(host: Host) -> Result<Self, String> {
        let screen = host.create_screen("main", "時計").ok_or("画面を作れない")?;
        host.set_grabbable(screen, true).map_err(|e| e.to_string())?;
        Ok(Self {
            host,
            screen,
            toggle: host.register_action("toggle", "時計を出す・隠す", ""),
            font: load_font()?,
            seconds: host.setting("seconds").as_deref() != Some("false"),
            visible: true,
            placed: false,
            drawn: String::new(),
        })
    }

    fn action(&mut self, action: Action, pressed: bool) {
        if pressed && Some(action) == self.toggle {
            self.visible = !self.visible;
            let _ = self.host.show(self.screen, self.visible && self.placed);
        }
    }

    fn frame(&mut self, _dt: f64) {
        // 頭の位置が分かるまで（SteamVR の起動前など）は None。次のフレームでまた試す。
        if !self.placed {
            if let Some(view) = self.host.view() {
                let offset = view.compose(&Pose::new(Vec3::new(0.0, -0.1, -0.8), Quat::IDENTITY));
                let place = Placement { anchor: Anchor::Space, offset, width_m: 0.4 };
                self.placed = self.host.place(self.screen, place).is_ok();
                let _ = self.host.show(self.screen, self.visible && self.placed);
            }
        }
        // 中身が変わった時だけ描く。
        let text = clock(self.seconds);
        if text != self.drawn {
            match self.host.set_pixels(self.screen, &draw(&self.font, &text), W, H) {
                Ok(()) => self.drawn = text,
                Err(e) => self.host.warn(&format!("描けない: {e}")),
            }
        }
    }
}

fn clock(seconds: bool) -> String {
    #[repr(C)]
    #[derive(Default)]
    struct SystemTime([u16; 8]); // 年 月 曜日 日 時 分 秒 ミリ秒
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLocalTime(t: *mut SystemTime);
    }
    let mut t = SystemTime::default();
    unsafe { GetLocalTime(&mut t) };
    let [_, _, _, _, h, m, s, _] = t.0;
    if seconds { format!("{h:02}:{m:02}:{s:02}") } else { format!("{h:02}:{m:02}") }
}

/// Windows に入っているフォント。日本語も出る。
fn load_font() -> Result<FontVec, String> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    for name in ["YuGothM.ttc", "meiryo.ttc", "msgothic.ttc", "segoeui.ttf"] {
        if let Ok(data) = std::fs::read(format!(r"{windir}\Fonts\{name}")) {
            if let Ok(font) = FontVec::try_from_vec_and_index(data, 0) {
                return Ok(font);
            }
        }
    }
    Err("フォントがない".into())
}

/// 暗い板の上に、白い文字を 1 行。色は、アルファを掛けた RGBA。
fn draw(font: &FontVec, text: &str) -> Vec<u8> {
    let mut rgba = [20, 20, 24, 230].repeat((W * H) as usize);
    let font = font.as_scaled(PxScale::from(110.0));
    let width: f32 = text.chars().map(|c| font.h_advance(font.glyph_id(c))).sum();
    let mut x = (W as f32 - width) / 2.0;
    let y = (H as f32 + font.ascent() + font.descent()) / 2.0;
    for c in text.chars() {
        let mut glyph = font.scaled_glyph(c);
        glyph.position = point(x, y);
        x += font.h_advance(glyph.id);
        let Some(outline) = font.outline_glyph(glyph) else { continue };
        let b = outline.px_bounds();
        outline.draw(|gx, gy, cover| {
            let (px, py) = (b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32);
            if (0..W as i32).contains(&px) && (0..H as i32).contains(&py) {
                let i = (py as usize * W as usize + px as usize) * 4;
                for v in &mut rgba[i..i + 4] {
                    *v = (*v as f32 + (255.0 - *v as f32) * cover) as u8;
                }
            }
        });
    }
    rgba
}

asprena_plugin::export_plugin!(MyPlugin);
```
