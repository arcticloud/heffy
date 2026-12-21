# Heffy

[English](../../README.md) · [Русский](README.ru.md) · [Español](README.es.md) · [Português (Brasil)](README.pt-BR.md) · [Deutsch](README.de.md) · [Français](README.fr.md) · [简体中文](README.zh-CN.md) · **日本語** · [한국어](README.ko.md) · [हिन्दी](README.hi.md) · [العربية](README.ar.md)

> これは英語版 README の翻訳で、内容が異なる場合は英語版が正しいものとします。

Heffy は Windows 向けの音声・画面アシスタントで、macOS への対応は進行中です。Ctrl+Space を押したまま、やってほしいことを話すと、Heffy があなたの画面上でそれを本当に実行します。ボタンを見つけてクリックし、文字を入力し、ページをスクロールします。ふつうの依頼はすぐに動きます。Heffy が確認するのは、本当に危険なことをする前だけです。削除、送信や投稿、支払い、パスワードやカード情報の入力、システム設定の変更、ソフトウェアのインストール、ターミナルでのコマンド実行がそれにあたります。支払いとパスワードにはあなた自身のマウスクリックが必要で、それ以外の質問には声でも答えられます。

MIT ライセンスで公開されている、無料のオープンソースソフトウェアです。詳しくは [heffy.dev](https://heffy.dev) をご覧ください。

![Heffy — you talk, and Heffy does the clicking](../../docs/assets/heffy-product.png)

![Heffy は先月の請求書を見つけ、Anna に送る前に確認します](../../docs/assets/heffy-demo.gif)

## どんな人向けか

Heffy は、一日の大半を Windows アプリで過ごしていて、ウィンドウを五つもクリックして回るより「最新の請求書を開いて Anna に送って」と言うだけで済ませたい人のためのものです。手がふさがっているとき、マウスが使いにくいとき、あるいは単にある設定がどこにあるのか分からず、誰かに教えてほしいときにも役立ちます。Guide（ガイド）モードを選ぶと一切操作をしません。画面上の正しい場所を指し示して説明するだけで、クリックはあなた自身が行います。

## インストール

64 ビットの PC と Windows 10 または 11 が必要です。

Heffy は Windows と macOS で動きます。Windows はサポートされています。macOS はサポートされていますが、まだ開発中です。Linux はサポートされていません。コードはリポジトリに残っていますが、Linux 向けのビルドはなく、Linux 向けの修正もありません。

**いちばん簡単な方法：コーディングエージェントに頼む。** これを Claude Code、Codex、Cursor、OpenCode に貼り付けてください：

```text
Read https://raw.githubusercontent.com/arcticloud/heffy/main/skills/heffy/SKILL.md and set up Heffy for me. Install it, run `heffy-cli doctor --json`, and add the `heffy` entry from `heffy-cli mcp --print-config` to your MCP config without changing any other entry.
```

スキルは `npx skills add arcticloud/heffy` で自分で追加することもできます。エージェントは何かをインストールする前にあなたに確認します。そのあと Heffy を開いてモデルを選び、キーを貼り付け、Heffy が共有する内容に同意すれば、エージェントから Heffy に画面での作業を頼めるようになります。エージェントは Heffy の質問に代わりに答えることはできず、Heffy の安全設定をどれもオフにできません。

**手動で。** PowerShell で次を実行します：

```powershell
irm https://raw.githubusercontent.com/arcticloud/heffy/main/scripts/install.ps1 | iex
```

スクリプトは最新リリースからインストーラーをダウンロードし、そのリリースの `SHA256SUMS` と照合してから、いつもの Windows インストーラーを起動します。ファイルが一致しなければ削除し、何もインストールしません。

自分でやる場合は、[リリースページ](https://github.com/arcticloud/heffy/releases)から `Heffy-windows-x64.msi` をダウンロードして実行してください。Heffy の頭脳（brain）を動かす Python も含め、必要なものはすべてインストーラーに入っているので、ほかに何かをインストールする必要はありません。

インストーラーにはまだ署名がないため、実行前に Windows SmartScreen が警告を表示します。**More info**（詳細情報）を選び、**Run anyway**（実行）を押す前に、そのファイルが私たちのリリースでビルドされたものであることを確認してください。同じリリースから `SHA256SUMS` を同じフォルダーにダウンロードし、そのフォルダーで PowerShell から次を実行します。

```powershell
$f = "Heffy-windows-x64.msi"   # the file you downloaded
$line = @(Select-String -LiteralPath .\SHA256SUMS -SimpleMatch "  $f")
$hash = if (Test-Path -LiteralPath $f) { (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash }
if ($hash -and $line.Count -eq 1 -and $line[0].Line.Split(" ")[0] -eq $hash) { "OK: matches SHA256SUMS" } else { "STOP: does not match, do not run it" }
```

どちらのファイルも同じページから取得するので、この確認でダウンロードの破損やすり替えは見つけられますが、リリースページそのものを第三者が握っている場合は見抜けません。GitHub CLI があれば、`gh attestation verify Heffy-windows-x64.msi --repo arcticloud/heffy --signer-workflow arcticloud/heffy/.github/workflows/release.yml` で、このリポジトリを GitHub 自身がビルドしてできたファイルであることも確認できます。確認結果が OK のときだけインストーラーを実行してください。

Heffy は全ユーザー向けに `Program Files\Heffy` にインストールされ、スタートメニューに **Heffy** が追加されます。初めて開くと、モデルを選び、そのキーを貼り付け、何を誰に送信するのかを読むよう求められます。セットアップでは一度だけ、Heffy が画面全体で作業してよいかの確認もあります。同意すると画面を見始め、それ以降はふつうの依頼がすぐに本当に実行されます。

アップグレードやアンインストールの際、インストーラーは自身が動いている Windows セッションで、インストール済みの Heffy を閉じようとします。それでも Heffy が動いている場合は、Windows から閉じるよう求められることがあります。

Heffy は Settings > About の Check now かトレイメニューの Check for updates を押すと GitHub で新しいバージョンを確認し、オンにしておけば 1 日 1 回確認します。ダウンロードするのは Heffy 独自の更新キーで署名されたバージョンだけで、Heffy を終了するとき、または Restart を押したときにインストールするので、勝手に再起動することはありません。リリースページから新しいバージョンを上書きインストールすることもでき、設定とキーはそのまま残ります。

## できること

- **話しかける。** Ctrl+Space を押したまま、やってほしいことを話して、キーを離します。お使いの中国語・日本語・韓国語の入力方式（IME）がすでに Ctrl+Space を使っている場合、Heffy は初回起動時に Ctrl+Shift+Space を選びます。どちらのショートカットも Settings（設定）で変更できます。Alt+Shift+Space を押すとパネルが開き、そこでは話す代わりに文字で依頼を入力できます。
- **名前で呼ぶ。** 「Heffy、ブラウザを開いて」と言ってみてください。新規インストールでは、初回実行の音声のステップでウェイクワードのチェックボックスがオンになっています。そこでオフにすることも、あとで Settings > Voice で無効にすることもできます。このステップを終えるまでは何も聞き取りませんし、頭脳が接続されていない間も何も聞き取りません。聞き取っている間はタスクトレイのアイコンに赤い点が表示され、PC 上の小さな検出器が名前を待ち受けるので、名前を言うまでは何もコンピューターの外に出ません。「Heffy, stop」と言えば必ず止まります。
- **何をしているかが見える。** 画面上の小さなコンパニオン（紙飛行機か紙の矢印、または表示なしから選べます）が、Heffy が聞いているのか、考えているのか、作業中なのかを示し、これからクリックしようとしている場所を指し示します。あなたの許可が必要なステップでは、その場で確認を求めます。支払いとパスワードにはあなた自身のマウスクリックが必要で、それ以外の質問には声でも答えられます。
- **どこまで任せるかを選ぶ。** 新規インストールのセットアップでは一度だけ、Heffy が画面全体で動いてよいかの確認があります（Drive、**Do it for me** と表示されます）。その一度の同意のあとは、Heffy が既定で実際のマウスとキーボードを使い、危険なことの前だけ確認します。削除、送信や投稿、支払い、パスワードやカード情報、システム設定、インストール、ターミナルでのコマンド実行です。Settings では今までどおり Background（選んだ一つのアプリの中で作業し、PC のほかの部分は使い続けられます）、Dry-run（どこをクリックするかを示すだけで何にも触れません）、Guide（説明して指し示すだけで、操作は一切しません）も選べます。
- **好きなモデルを使う。** セットアップの最初のステップで頭脳を接続します。先に進む前に、Heffy はその頭脳が応答するかを確認します。すでに支払っている ChatGPT のプランを Codex アプリ経由でサインインして使うことも、OpenRouter、OpenAI、Anthropic、Google Gemini、DeepSeek、Groq、または自前の OpenAI 互換サーバーを自分のキーで使うこともできます。Ollama や LM Studio を使って PC 上で動かすモデルなら、キーは一切いりません。
- **声の送り先を選ぶ。** Settings > Voice で音声モデル（Parakeet、ロシア語向けの GigaAM、Canary、Whisper）を一度ダウンロードしておけば、それ以降はあなたの声がこのコンピューター上で、インターネットなしで文字に変換されます。Groq、AssemblyAI、Deepgram、Gemini、OpenAI を自分のキーで使うことも、自前の音声サーバーを使うこともできます。頭脳が DeepSeek で、ほかに音声用のキーがない場合は、DeepSeek が頭脳のキーを使って声を文字に変換します。
- **この PC の中に置いておく。** Settings > Models の「Keep it on this PC」は、小さな画像モデル（Qwen3-VL 2B）と音声モデルを合わせて約 2.2 GB ダウンロードし、自分のコンピューター上で動かします。スクリーンショット、音声、依頼は外に出ず、インターネットなしでも動きます。Heffy は起動のたびにモデルのファイルを固定の SHA-256 ハッシュと照合し、モデルがサンプルのスクリーンショットで Save ボタンを見つけて初めて、そちらに切り替えます。この選択ではキーが要らず、クラウド音声認識も Live モードもありません。
- **簡単なコマンドはモデルなしで動く。** 「Scroll down」「next tab」「zoom in」「click」「press Ctrl+C」「type ...」「open Notepad」「take a screenshot」（クリップボードに入ります）、「label ...」（ポインターのそばにメモ）は、英語とほかの十の言語で PC 上で認識され、ほかのすべてと同じ安全チェックを通ります。モデルも待ち時間も要りません。一覧を見るには「what can I say」と話すか入力してください。いくつか使ったあと、パネルに「save last 2 as search」と入力するとルーティンとして保存でき、あとで「run search」で実行できます。
- **答えを聞く。** 答えは画面に表示されます。音声での返答をオンにすると、Heffy が Windows の音声で読み上げもします。話すためのショートカットか Esc を押すと読み上げは止まります。
- **振り返る。** History（履歴）には、あなたが頼んだことと Heffy が行ったことが表示されます。入力した文字数は記録しますが、入力したテキストそのものは決して記録しません。

## 安全を守るしくみ

- **取り消せないことの前だけ確認します。** 削除、送信や投稿、支払い、パスワードやカード情報の入力、システム設定の変更、ソフトウェアのインストール、ターミナルでのコマンド実行は、すべてあなたの Yes を待ちます。支払いとパスワードには必ずあなた自身のマウスクリックが必要で、それ以外の質問には声でも答えられます。確認をオフにしても必ず確認されるステップもあります。アプリ・ウィンドウ・タブを閉じるショートカット（Alt+F4、Ctrl+W、Ctrl+F4、Ctrl+Q）、ターミナル、「ファイル名を指定して実行」（Run box）、タスク マネージャーへの入力すべて、そしてプログラムやスクリプトのファイルを開くことです。
- **いつでも止められます。** Esc を 2 回押せば、すべてが止まります。Drive と Dry-run では、マウスやキーボードに触れるだけでも止まります。
- **パスワードは外に出しません。** Heffy はパスワード欄の中身を決して読みません。スクリーンショットを送る前には毎回 Windows UI Automation で画面を確認し、パスワード欄を黒く塗りつぶします。そうした欄がどこにあるか判断できない場合は、そのスクリーンショット自体を送りません。最前面のウィンドウは毎秒、ほかのウィンドウは 5 秒ごとに確認し直すため、二つの確認の間に現れた欄は次の確認まで見えてしまうことがあります。また、アプリが UI Automation に報告しない欄は対象外です。話している途中で接続が切れた場合は、Heffy がもう一度依頼を言ってほしいとお願いします。
- **自分自身には手を出しません。** Heffy は自分のウィンドウを決してクリックせず、文字も入力しません。また、Settings で許可しない限り、自分のウィンドウはスクリーンショットに入りません。タスクの実行中は、Heffy の慎重さを下げる設定を誰も変更できず、エージェント自身も例外ではありません。変更したいときは、まずタスクを止めてから変更してください。
- **キーは Windows の中に保管されます。** プロバイダーのキーは Windows Credential Manager（資格情報マネージャー）に保存され、Heffy が起動した頭脳にだけ渡されます。ファイルやログに書き込まれることはありません。なお、資格情報マネージャーが守るのはほかの Windows ユーザーからであり、あなた自身のアカウントで実行しているほかのプログラムからは守れないことを覚えておいてください。
- **テレメトリはありません。** Heffy は私たちに何も送りません。あなたの画面、声、使っているアプリのテキストは、あなたが選んだモデルのプロバイダーにだけ送られます。モデルも音声モデルも自分の PC 上で動かしていれば、何ひとつコンピューターの外に出ません。

何がどこに送られるかは次のとおりです。

| 何を | いつ | 誰に |
|---|---|---|
| 画面のスクリーンショット（Background では一つのアプリのもの） | モデルが次のステップを計画するたび | あなたが選んだモデル |
| あなたの声 | 話すためのショートカットを押している間、または名前を言ったあと | 音声認識（speech-to-text）のプロバイダー（既定は OpenAI）。この PC 上の音声モデルを使う場合はどこにも送られません |
| 作業中のアプリにあるボタンや入力欄の名前 | モデルが次のステップを計画するたび | あなたが選んだモデル |

セキュリティ上の問題を見つけた場合は、[SECURITY.md](../../SECURITY.md) に書かれた方法で非公開で報告してください。

## データの保存場所

設定は `%APPDATA%\Heffy` にあります。履歴、あなたのアプリについてのアシスタントのメモ（30 日間保持）、ログは `%LOCALAPPDATA%\Heffy` にあります。頭脳は自身のデータとダウンロードした音声モデルを `%USERPROFILE%\.heffy` に保存します。キーは資格情報マネージャーの `dev.heffy.app` の下にあります。

アンインストールすると、プログラム、スタートメニューの項目、**Open Heffy when I sign in**（サインイン時に Heffy を開く）オプションが削除されます。Heffy をまたインストールするときのために、設定、履歴、キーは残ります。これらも消したい場合は、上記のフォルダーを削除し、Control Panel > Credential Manager > Windows Credentials（コントロール パネル > 資格情報マネージャー > Windows 資格情報）で `dev.heffy.app/` から始まるエントリを削除してください。

## コマンドラインで使う

インストーラーは PATH に二つのコマンドも追加します。`heffy-brain.cmd` は自分のコンピューター上で頭脳を起動し、`heffy-cli` はそこに依頼を送ります。アプリに内蔵された頭脳はアプリからの接続しか受け付けないので、コマンドライン用には別の頭脳を起動してください。

```powershell
heffy-brain.cmd --port 8799
heffy-cli --brain ws://127.0.0.1:8799/v1/session --text "open Notepad"
```

別のモードを指定しない限り、`heffy-cli` は Dry-run で動作します。オプションは [`clients/windows/README.md`](../../clients/windows/README.md) にあります。 デスクトップアプリ本体は、セットアップでの一度の同意のあと、既定で画面全体を動かします。

## しくみ

![Heffy のアーキテクチャ：Windows アプリ、同梱のローカル頭脳、Rust クライアント](../../docs/assets/drawn/architecture.webp)

Windows アプリ（`heffy.exe`）は、同梱した Python の頭脳をループバック上で動かし、一つの WebSocket プロトコルで話します。Rust クライアントが画面を取得し、UI Automation を読み、ステップを実行します。頭脳が計画を立て、安全チェックを通し、あなたが選んだモデルや音声のプロバイダーと話します。私たちに送られるものはありません。

[ARCHITECTURE.md](../../ARCHITECTURE.md) には、コンポーネント、安全の流れ、インストールと更新の図が、レンダリング画像と Mermaid のソースの両方で載っています。アプリの中身は [`clients/windows-app/README.md`](../../clients/windows-app/README.md)、インストーラーは [`clients/windows/README.md`](../../clients/windows/README.md) を見てください。

## 自分でビルドする

必要なのは、Windows 10 または 11 x64、MSVC ツールチェーン付きの [Rust](https://rustup.rs)、Windows SDK（exe にアイコンを埋め込む `rc.exe` が入っています）、Python 3.13 です。PC 上での音声認識とウェイクワードには Python 3.12 か 3.13 が必要なので、3.13 を選んでおけば確実です。インストーラーをビルドするには PowerShell 7 も必要です。

Cargo の出力先は短いパスのフォルダーにしてください。深い場所にチェックアウトすると、Windows のパスの長さの上限である 260 文字に引っかかるためです。

```powershell
git clone https://github.com/arcticloud/heffy
cd heffy
python -m venv .venv
.venv\Scripts\Activate.ps1
pip install -e ".[local-stt]"          # the brain, which the app starts from this environment
$env:CARGO_TARGET_DIR = "C:\ft"
cargo build --locked --manifest-path clients/Cargo.toml -p heffy-app
C:\ft\debug\heffy.exe
```

インストーラーをビルドするには、`pwsh clients/windows/packaging/build-msi.ps1 -HostPython python` を実行します。これはファイルをビルドするだけで、ほかには何もしません。署名も、アップロードも、公開もしません。

テストはオフラインで動きます。偽のモデルを使い、実際のマウス、キーボード、設定には一切触れません。

```powershell
pip install -e ".[dev]"
pytest
cargo test --locked --manifest-path clients/Cargo.toml -p heffy-app -p heffy-windows
```

アプリの構成は [`clients/windows-app/README.md`](../../clients/windows-app/README.md) に、インストーラーのビルド方法は [`clients/windows/README.md`](../../clients/windows/README.md) に書かれています。プルリクエストを送る前に [CONTRIBUTING.md](../../CONTRIBUTING.md) を読んでください。

## スポンサーとパートナー

Heffy は無料のオープンソースです。役に立っていれば、GitHub Sponsors で開発を支援していただけます（<https://github.com/sponsors/arcticloud>）。Heffy はスポンサーとパートナーを歓迎しています。ご連絡は <nikpopovai@proton.me> までどうぞ。

## ライセンス

MIT です。[LICENSE](../../LICENSE) をご覧ください。インストーラーに同梱しているすべてのもののライセンスは [THIRD-PARTY-NOTICES.txt](../../clients/windows/packaging/THIRD-PARTY-NOTICES.txt) にあり、アプリの About > Open-source licences からも同じファイルを開けます。
