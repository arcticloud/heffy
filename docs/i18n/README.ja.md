<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/title-phone.webp">
    <img src="../../docs/assets/readme/title.webp" width="100%" alt="Heffy。話しかければ、クリックしてくれます。Windows向けの無料音声エージェントです。">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/hero-phone.webp">
    <img src="../../docs/assets/readme/hero.webp" width="100%" alt="アニメーションデモでは、「Heffy、先月の請求書を見つけてアンナにメールして」と話しかけます。Heffyは3つのファイルを選んで新しいメールに添付し、送信する前に「アンナにメールを送りますか？」と尋ねます。">
  </picture>
</p>

<p align="center">
  <a href="https://github.com/arcticloud/heffy/releases/latest/download/Heffy-windows-x64.msi"><img src="../../docs/assets/readme/btn-get.webp" height="52" alt="Windows版をダウンロード"></a>
  <a href="#何ができますか"><img src="../../docs/assets/readme/btn-what.webp" height="52" alt="何ができますか？"></a>
  <a href="#安全ですか"><img src="../../docs/assets/readme/btn-safe.webp" height="52" alt="安全ですか？"></a>
</p>

<p align="center">
  <strong>やりたいことを話すか文字で入力すると、HeffyがWindowsアプリ上で代わりにクリックや入力をしてくれます。</strong><br>
  Heffyはまだ初期バージョンで、オープンに開発しています。途中で止まってしまったら、<a href="https://github.com/arcticloud/heffy/issues">Issues</a>で教えてください。
</p>

[English](../../README.md) · [Русский](README.ru.md) · [Español](README.es.md) · [Português (Brasil)](README.pt-BR.md) · [Deutsch](README.de.md) · [Français](README.fr.md) · [简体中文](README.zh-CN.md) · **日本語** · [한국어](README.ko.md) · [हिन्दी](README.hi.md) · [العربية](README.ar.md)

> これは英語版 README の翻訳で、内容が異なる場合は英語版が正しいものとします。

## 何ができますか？

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/bento1-phone.webp">
    <img src="../../docs/assets/readme/bento1.webp" width="100%" alt="名前を一度呼ぶだけで、そのまま続けて話せます。「Heffy、Edgeを開いて」のあとに「新しいタブ」、「Pinterestを開いて」と続けられます。たとえば「Heffy、ブラウザを開いて」のように、名前でアプリやサイトを開きます。また、保存ダイアログの「PDFとしてエクスポート」のように、名前で指定したボタンを押してくれます。">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/bento2-phone.webp">
    <img src="../../docs/assets/readme/bento2.webp" width="100%" alt="バックグラウンドモードでは、Wordで入力を続けている間に、HeffyがExcelにグラフを追加します。2台目のモニターにもついてきます。「下にスクロールして」などのクイックコマンドは11言語に対応しており、モデルを使わずにPC上で動きます。">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/bento3-phone.webp">
    <img src="../../docs/assets/readme/bento3.webp" width="100%" alt="HeffyはOpenAI、Claude、Gemini、DeepSeek、OpenRouterのモデルに対応しているほか、OllamaやLM Studio、自分のPC上にあるモデルも使えます。9種類のコンパニオンから1つを選ぶことも、なしにすることもできます。">
  </picture>
</p>

ほかにも頼めることは、[20のリクエスト例](../../docs/guide/what-heffy-can-do.md)で紹介しています。

## 安全ですか？

開く、クリックする、スクロールする、入力するといった普段の操作は、Heffyがそのまま実行します。一方で、次のような影響の大きい操作では、いったん止まって先に確認します。

- 削除、送信、投稿
- 決済、またはパスワードやカード情報の入力
- システム設定の変更やソフトウェアのインストール
- ターミナルコマンドの実行

声で答えられる場合が多いです。決済やパスワードについては、必ずご自身でクリックする必要があります。いつでも**Escを素早く2回押せばHeffyを止められます**。

Heffyは画面を読み間違えることもあるため、メールの送信を許可する前に宛先と添付ファイルを確認してください。詳しいルールと、問題を非公開で報告する方法は[SECURITY.md](../../SECURITY.md)をご覧ください。

## PCの外に何が送られますか？

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/privacy-phone.webp">
    <img src="../../docs/assets/readme/privacy.webp" width="100%" alt="2つの一覧です。PC内に残るのは、名前の呼びかけ待機、Windows 資格情報マネージャーに保存されたAPIキー、クイックコマンド、設定、ログです。選んだモデルには、リクエスト内容、スクリーンショット、アプリ内のテキスト、ボタン名、そしてクラウド音声認識を使う場合は音声が送られます。">
  </picture>
</p>

クラウドモデルを使う場合、リクエスト内容、スクリーンショット、アプリ内のテキスト、ボタン名が選んだプロバイダーに送られます。メモリを有効にしていると、最近のタスクの要約も一緒に送られることがあります。クラウドの安全性チェッカーを選んだ場合は、そのチェッカーにも実行しようとする操作とスクリーンショットが送られます。クラウド音声認識では、音声が文字起こしサービスに送られます。

**Keep it on this PC**（このPC内で完結させる）を選ぶと、モデルのダウンロード後は画面解析、音声処理、手順の計画がすべてPC内にとどまります。ほかのアプリは普段どおり動くので、送ったメールはそのまま相手に届きます。

Heffyに1つのウィンドウだけを見せたい場合は、**Private mode: one app**（プライベートモード：1つのアプリのみ）を選んでください。Windowsがパスワード欄として認識する入力欄は黒く塗りつぶしますが、アプリによってはパスワード欄として明示されていないこともあります。APIキーはWindows 資格情報マネージャーに保存され、クラッシュレポートは自分で有効にしない限りオフになっています。詳しくは[安全性とプライバシー](../../docs/guide/safety.md)をご覧ください。

## インストールするには？

64ビットPC上のWindows 10または11が必要です。PowerShellで次の1行を実行してください。

```powershell
irm https://raw.githubusercontent.com/arcticloud/heffy/main/scripts/install.ps1 | iex
```

この[スクリプト](../../scripts/install.ps1)は最新のインストーラーをダウンロードし、SHA-256ハッシュを確認してからWindows インストーラーを起動します。Pythonは同梱されています。[Heffy-windows-x64.msi](https://github.com/arcticloud/heffy/releases/latest/download/Heffy-windows-x64.msi)を自分で直接ダウンロードすることもできます。

<details>
<summary>MSIを手動で確認する</summary>

[SHA256SUMS](https://github.com/arcticloud/heffy/releases/latest/download/SHA256SUMS)をMSIと同じフォルダにダウンロードし、そのフォルダで次を実行します。結果に`OK`と表示された場合のみ、MSIを開いてください。

```powershell
$f = "Heffy-windows-x64.msi"
$line = @(Select-String -LiteralPath .\SHA256SUMS -SimpleMatch "  $f")
$hash = if (Test-Path -LiteralPath $f) { (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash }
if ($hash -and $line.Count -eq 1 -and $line[0].Line.Split(" ")[0] -eq $hash) { "OK: matches SHA256SUMS" } else { "STOP: does not match, do not run it" }
```

このMSIはまだ署名されていないため、SmartScreenで「不明な発行元」という警告が出ることがあります。ハッシュが一致していれば、**More info**（詳細情報）を選び、次に**Run anyway**（実行）を選択してください。

このファイルをどのワークフローがビルドしたかを、GitHub CLIで確認することもできます。

```powershell
gh attestation verify Heffy-windows-x64.msi --repo arcticloud/heffy --signer-workflow arcticloud/heffy/.github/workflows/release.yml
```

</details>

これとは別に、[macOSアプリ](../../app/)と[Linuxクライアントのプレビュー版](../../clients/README.md#linux-client)もあります。

### 1分で試してみる

セットアップでモデルを選び、**Do it for me**（代わりに操作する）を選択して、名前の呼びかけ待機をオンにします。あとは次を試してみてください。

1. 「**Heffy、メモ帳を開いて**」と話しかけます。クリックしなくてもメモ帳が開きます。
2. 空のメモ帳の中をクリックし、**Ctrl+Space**を押したまま「**こんにちはと入力して**」と言ってキーを離します。文字が表示されます。
3. 同じキーを押したまま「**元に戻して**」と言うと、その文字が消えます。

Heffyのパネルにリクエストを文字で入力することもできます。そのほかの使い方は[スタートガイド](../../docs/guide/getting-started.md)にまとめてあり、うまく動かないときは[トラブルシューティング](../../docs/guide/troubleshooting.md)が役立ちます。

## 仕組み

WindowsアプリはRustで書かれており、PC上でPythonプロセスを起動します。このプロセスが、選んだモデルを使って各手順を計画し、アプリがクリックや入力を行う前にその内容を確認します。[CLIとMCPサーバー](../../skills/heffy/SKILL.md)を使えば、コーディングエージェントからHeffyをセットアップすることもできます。

<details>
<summary>各部分のつながりと、アップデートの確認方法</summary>

```mermaid
flowchart TD
  W[Windows app] --> C[Rust client core]
  C <--> B[Local Python brain]
  C <--> I[Windows capture and input]
  L[Rust CLI clients] <--> B
  B <--> M[Local models]
  B <-->|If selected| P[Cloud model and speech providers]
```

2つのプロセスは、ローカルのWebSocket（`/v1/session`）で通信します。アップデート確認をオンのままにしておくと、Heffyは1日に1回アップデートを確認します。インストールする前に、署名付きマニフェスト、バージョン、ダウンロードしたファイルのSHA-256ハッシュを検証します。検証に通らなかったアップデートはインストールされません。詳しくは[アップデートのリリースについて](../../docs/releasing-updates.md)をご覧ください。

[Windowsアプリ](../../clients/windows-app/README.md) · [Rustクライアント](../../clients/README.md) · [Pythonブレイン](../../src/heffy/) · [プロトコル](../../protocol/)

</details>

## ソースからビルドする

Windows x64環境で、Python 3.13、MSVCツールチェーン版のRust、Visual Studio C++ Build Tools、Windows SDKをインストールしてください。パスの短いフォルダで次を実行します。

```powershell
git clone https://github.com/arcticloud/heffy.git
cd heffy
python -m venv .venv
.\.venv\Scripts\Activate.ps1
python -m pip install -e ".[local-stt]"
$env:CARGO_TARGET_DIR = Join-Path $PWD "target"
cargo build --locked --manifest-path clients/Cargo.toml -p heffy-app
.\target\debug\heffy.exe
```

インストーラーの作成手順は[MSIをビルドする](../../clients/windows/README.md)で説明しています。修正やアイデアを送りたい場合は、まず[CONTRIBUTING.md](../../CONTRIBUTING.md)をご覧ください。

## Heffyの成長に協力しませんか？

**Heffyは無料のオープンソースです。これからもそうあり続けたいと考えています。** もし御社でプロジェクトを支援したい、Heffyを使って何か作りたい、あるいは社内チーム向けのバージョンが必要でしたら、ぜひお話ししましょう。

<p align="center">
  <a href="https://go.cloudroom.dev/ua5012bd06" rel="sponsored noopener"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/cloudroom-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/cloudroom.webp" width="99%" alt="Cloudroomで構築：Heffyのコードを書くエージェントはCloudroom上で動いています。オープンソースのクラウドエージェントを使い、どのモデル、どのエージェント基盤、どのサブスクリプションにも対応します。Cloudroomを試す。"></picture></a>
</p>

<p align="center">
  <a href="mailto:nikpopovai@proton.me"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/your-logo-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/your-logo.webp" width="99%" alt="ここにあなたのロゴを：この枠は空いています。プロジェクトを支援すると、このページのまさにここにロゴを掲載できます。お問い合わせください。"></picture></a>
</p>

### Heffy作者によるその他のプロジェクト

<p align="center">
  <a href="https://nikpopov.com"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/nik-popov-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/nik-popov.webp" width="49%" alt="制作はNik Popov (@nikpopov.ai)。HeffyをはじめとするAIツールを作っています。nikpopov.comを見る。"></picture></a>
  <a href="https://www.skool.com/gridme-ai-animation-2d-3d-2127"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/gridme-club-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/gridme-club.webp" width="49%" alt="SkoolのGridMe：AIで作るアニメーション動画。Claude、ChatGPT、Gemini向けに90以上のスタイルを用意しています。7日間無料、その後は月額$39。GridMeに参加する。"></picture></a>
</p>

### 作者からの新作

<p align="center">
  <a href="https://nikpopov.com/editing"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/gridme-edit.webp" width="270"><img src="../../docs/assets/readme/partners/gridme-edit.webp" width="32.5%" alt="GridMe Edit、$87：自分で撮影するだけで、AIエージェントが動画を編集します。GridMe Editを手に入れる。"></picture></a>
  <a href="https://nikpopov.com/ai-double"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/ai-double.webp" width="270"><img src="../../docs/assets/readme/partners/ai-double.webp" width="32.5%" alt="あなたのAI分身、$67：最初に一度撮影しておけば、あとは書いた言葉を何でも分身が話します。AI分身を見る。"></picture></a>
  <a href="https://dmtrigger.app"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/dm-trigger.webp" width="270"><img src="../../docs/assets/readme/partners/dm-trigger.webp" width="32.5%" alt="DM Trigger、無料：自分のサーバーで動かせる、Instagram向けManyChatのオープンソース代替ツール。DM Triggerを開く。"></picture></a>
</p>

<p align="center">
  <a href="https://nikpopov.com/3d"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/gridme-3d-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/gridme-3d.webp" width="49%" alt="GridMe 3D、$147：AIエージェントにBlenderでの3D動画制作を教えられます。GridMe 3Dを手に入れる。"></picture></a>
  <a href="https://nikpopov.com/content-factory"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/content-factory-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/content-factory.webp" width="49%" alt="Content Factory、$297：アイデアを探し、台本を書き、Reelsを作って投稿まで行います。Content Factoryを見る。"></picture></a>
</p>

<p align="center">
  <picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/waitlist-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/waitlist.webp" width="99%" alt="バイブコーディング講座を準備中で、まもなく公開予定です。ウェイトリストに登録すると、セキュリティスキルパックをプレゼントします。"></picture>
</p>

**一緒に何か作りましょう。** Heffyに操作してほしいアプリやサービスがあれば、連携して動くようにできます。

**チーム向けのバージョン。** 独自のアプリやルールで動いているチームに合わせて、Heffyをセットアップできます。

スポンサー、パートナーシップ、カスタム開発のお問い合わせ： [nikpopovai@proton.me](mailto:nikpopovai@proton.me)

Heffyが役に立っているなら、[GitHubでスポンサーになる](https://github.com/sponsors/arcticloud)こともできます。

元のプロジェクトを作った[Walid Boulanouar](https://github.com/walidboulanouar)さんとコントリビューターの皆さんに感謝します。

## ライセンス

[MIT](../../LICENSE) · [サードパーティに関する通知](../../clients/windows/packaging/THIRD-PARTY-NOTICES.txt)
