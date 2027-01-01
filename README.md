<div align="center">

<h1><img src="assets/icons/splash.png" alt="Asprena" width="420"></h1>

### VR から、出なくていい。

[![安定版をダウンロード](https://img.shields.io/github/v/release/orthosom-nia/Asprena?label=%E5%AE%89%E5%AE%9A%E7%89%88%E3%82%92%E3%83%80%E3%82%A6%E3%83%B3%E3%83%AD%E3%83%BC%E3%83%89&style=for-the-badge&labelColor=1f1b24&color=e8385a)](https://github.com/orthosom-nia/Asprena/releases/latest/download/Asprena-windows-x64.zip)
[![ベータ版をダウンロード](https://img.shields.io/static/v1?label=%E3%83%99%E3%83%BC%E3%82%BF%E7%89%88%E3%82%92%E3%83%80%E3%82%A6%E3%83%B3%E3%83%AD%E3%83%BC%E3%83%89&message=v0.1.0-beta.2&style=for-the-badge&labelColor=1f1b24&color=4c566a)](https://github.com/orthosom-nia/Asprena/releases/download/v0.1.0-beta.2/Asprena-0.1.0-beta.2-windows-x64.zip)

<img src="docs/watch.png" alt="手首メニュー" width="300">

<img src="docs/keyboard.png" alt="キーボード" width="760">

</div>

SteamVR の中に、PC の画面・手首メニュー・キーボードを出すアプリです。VRChat などのゲームをしながら使えるよう、軽さを大事にして作っています。

*Asprena is a lightweight SteamVR overlay that shows your desktop, a wrist menu and a PC keyboard in VR. The app itself is available in English and Japanese; the documents are in Japanese. Issues in English are welcome.*

> [!NOTE]
> **公開したばかりのアプリです。** 0.1.0 は最初の安定版ですが、長く試した版ではありません。自動の試験は通していますが、作者の環境以外の PC・ヘッドセット・コントローラーでは未検証です。安定版とベータ版の違いは、更新の届き方です。安定版は月に 1 回まとめて（緊急の修正はすぐに）、ベータ版は新しい機能や修正ができしだい届きます。試してくれる人がまだいないので、安定版も動作を保証する物ではありません。不具合は [issue](https://github.com/orthosom-nia/Asprena/issues) で知らせてください。返事には時間がかかることがあります。

## できること

- **画面を出す**: モニターやウィンドウを何枚も出して、好きな場所に置けます。コントローラーで指して、クリックやスクロールができます。
- **手首メニュー**: 左手の甲を見ると、時計・バッテリー・通知・再生中の曲と、よく使うボタンが出ます。
- **キーボード**: 本物のキーボードと同じ入力を送ります。日本語は、いつもの Windows の IME で打てます（[Sweet IME](https://github.com/frost-1256/sweet-ime) がおすすめ）。
- **通知**: Discord など、Windows の通知を VR の中に出します。
- **UAC に答える**: 管理者モードでは、Windows の UAC の確認にも VR の中で答えられます。
- **プラグイン**: VRChat の参加・退出の通知などを足せます。欲しい物は、[AI に作ってもらう](docs/PLUGIN_AI.md)こともできます。

## 始め方

必要な物:

- Windows 11（64 ビット）。Windows 10 では試していません（1903 より古い版では、画面を映せません）。
- [SteamVR](https://store.steampowered.com/app/250820/SteamVR/)
- Pico・Quest（Touch）・Index のコントローラー。ほか（Vive ワンドなど）は初期の割り当てがなく、SteamVR の設定で自分で割り当てる必要があります。

1. 上のボタンか [Releases](https://github.com/orthosom-nia/Asprena/releases) から zip をダウンロードして、展開します。
2. 中の `asprena.exe` を起動します。Windows の警告が出たら、「詳細情報」→「実行」を押します。
3. SteamVR を起動して、ヘッドセットをかぶります。最初に、操作の説明が VR の中に出ます。
4. 左手の **X** を 2 回押すと（Index は **A**）、PC の画面が目の前に出ます。

次からは、SteamVR と一緒に起動します。ほかの操作は [使い方](docs/USAGE.md) にあります。

警告が出るのは、コード署名がないためです。Windows 11 の「スマート アプリ コントロール」がオンの PC では、起動できないことがあります。

## プライバシー

あなたや PC の情報は、何も送りません。Asprena の通信は、GitHub に新しい版を確かめに行く時と、それをダウンロードする時だけです。設定でオフにできます。

プラグインは Asprena と同じ権限で動き、通信もできます。信頼できる物だけを入れてください。

## 文書

- [使い方](docs/USAGE.md)
- [プラグインを AI に作ってもらう](docs/PLUGIN_AI.md) ・ [プラグインの作り方](docs/PLUGIN_API.md)
- [ビルド](https://github.com/orthosom-nia/Asprena/blob/main/docs/BUILD.md) ・ [作り](https://github.com/orthosom-nia/Asprena/blob/main/docs/ARCHITECTURE.md)
- [脆弱性の報告](https://github.com/orthosom-nia/Asprena/blob/main/SECURITY.md)

## ライセンス

[GNU GPL v3](LICENSE) 以降です。プラグインには好きなライセンスを付けられます。「Asprena」の名前とアイコンは、改造した物や別のアプリには使えません。詳しくは [LICENSE-EXCEPTIONS.md](LICENSE-EXCEPTIONS.md)、使っている部品の表記は [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) にあります。
