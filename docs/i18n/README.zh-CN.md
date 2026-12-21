# Heffy

[English](../../README.md) · [Русский](README.ru.md) · [Español](README.es.md) · [Português (Brasil)](README.pt-BR.md) · [Deutsch](README.de.md) · [Français](README.fr.md) · **简体中文** · [日本語](README.ja.md) · [한국어](README.ko.md) · [हिन्दी](README.hi.md) · [العربية](README.ar.md)

> 本文译自英文 README，两者不一致时以英文版为准。

Heffy 是一款 Windows 上的语音和屏幕助手，macOS 支持正在开发中。按住 Ctrl+Space，说出你想做的事，Heffy 就会在你的屏幕上真正把它做完：找到按钮、点击它、输入文字、滚动页面。普通的请求会立刻执行。只有在真正危险的行动之前，Heffy 才会先问你：删除、发送或发布、付款、输入密码或银行卡资料、修改系统设置、安装软件，以及在终端里运行命令。付款和密码需要你本人用鼠标点击；其他问题可以用语音回答。

它免费开源，采用 MIT 许可证。更多介绍请见 [heffy.dev](https://heffy.dev)。

![Heffy — you talk, and Heffy does the clicking](../../docs/assets/heffy-product.png)

![Heffy 找到上个月的发票，并在发送给 Anna 之前先询问](../../docs/assets/heffy-demo.gif)

## 适合谁用

Heffy 适合整天在 Windows 应用里工作的人：与其点开五个窗口，不如直接说一句“打开我最近的那张发票，发给 Anna”。当你腾不出手、用鼠标不方便，或者只是不知道某个设置藏在哪里、想让人指给你看时，它也能帮上忙。如果你选择 Guide（引导）模式，它完全不动手：只在屏幕上指出正确的位置并加以说明，由你自己去点击。

## 安装

你需要一台装有 Windows 10 或 11 的 64 位电脑。

Heffy 可在 Windows 和 macOS 上运行。Windows 已支持。macOS 已支持，但仍在开发中。Linux 不支持：代码仍留在仓库里，但没有 Linux 构建版本，也没有针对 Linux 的修复。

**最简单的办法：让你的编程智能体来安装。** 把下面这段粘贴到 Claude Code、Codex、Cursor 或 OpenCode 中：

```text
Read https://raw.githubusercontent.com/arcticloud/heffy/main/skills/heffy/SKILL.md and set up Heffy for me. Install it, run `heffy-cli doctor --json`, and add the `heffy` entry from `heffy-cli mcp --print-config` to your MCP config without changing any other entry.
```

你也可以自己用 `npx skills add arcticloud/heffy` 添加这个 skill。智能体在安装任何东西之前都会先问你。之后你打开 Heffy，选一个模型，粘贴它的密钥，并同意 Heffy 会分享的内容；从此智能体就能让 Heffy 在你的屏幕上干活。它不能替你回答 Heffy 的问题，也不能关掉 Heffy 的任何安全设置。

**手动安装。** 在 PowerShell 中运行：

```powershell
irm https://raw.githubusercontent.com/arcticloud/heffy/main/scripts/install.ps1 | iex
```

脚本会从最新发布版本下载安装包，用该版本的 `SHA256SUMS` 核对，只有核对通过才启动普通的 Windows 安装程序。如果文件不匹配，脚本会删掉它，什么都不安装。

或者自己动手：从 [releases 页面](https://github.com/arcticloud/heffy/releases)下载 `Heffy-windows-x64.msi` 并运行。安装包里已经包含了所需的一切，包括运行 Heffy 大脑的 Python，所以不需要再另外安装任何东西。

安装包目前还没有签名，因此在运行前 Windows SmartScreen 会发出警告。在你选择 **More info**（更多信息），再点 **Run anyway**（仍要运行）之前，请先确认这个文件确实是我们的发布流程构建出来的。从同一个发布页面把 `SHA256SUMS` 下载到同一个文件夹，然后在该文件夹中用 PowerShell 运行：

```powershell
$f = "Heffy-windows-x64.msi"   # the file you downloaded
$line = @(Select-String -LiteralPath .\SHA256SUMS -SimpleMatch "  $f")
$hash = if (Test-Path -LiteralPath $f) { (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash }
if ($hash -and $line.Count -eq 1 -and $line[0].Line.Split(" ")[0] -eq $hash) { "OK: matches SHA256SUMS" } else { "STOP: does not match, do not run it" }
```

两个文件来自同一个页面，所以这一步能发现下载损坏或被替换的情况，但如果发布页面本身被别人控制，它就查不出来了。如果你装了 GitHub CLI，还可以运行 `gh attestation verify Heffy-windows-x64.msi --repo arcticloud/heffy --signer-workflow arcticloud/heffy/.github/workflows/release.yml`，它会核实这个文件确实是 GitHub 自己为本仓库构建出来的。只有检查结果显示 OK 时，才运行安装包。

Heffy 会为所有用户安装到 `Program Files\Heffy`，并在开始菜单中添加 **Heffy**。第一次打开时，它会请你选择一个模型、粘贴对应的密钥，并阅读它会发送哪些内容、发给谁。设置过程还会一次性征求你的同意，让 Heffy 在整个屏幕上工作。你同意之后，它才会开始查看你的屏幕；从此普通请求会立刻、真正地执行。

升级或卸载时，安装程序会尝试在它所在的 Windows 会话中关闭已安装的 Heffy。如果 Heffy 仍在运行，Windows 可能会请你手动关闭它。

在 Settings > About 中按 Check now，或在托盘菜单中按 Check for updates 时，Heffy 会到 GitHub 检查新版本；如果保持开启，每天还会检查一次。它只下载用 Heffy 自己的更新密钥签名的版本，并在你退出 Heffy 或按 Restart 时安装，所以它从不自行重启。你也可以从 releases 页面直接覆盖安装新版本，设置和密钥都会保留。

## 它能做什么

- **跟它说话。** 按住 Ctrl+Space，说出要做的事，然后松开。如果你的中文、日文或韩文输入法已经占用了 Ctrl+Space，Heffy 第一次启动时会改用 Ctrl+Shift+Space。这两个快捷键都可以在 Settings（设置）中修改。按 Alt+Shift+Space 会打开面板，你也可以在那里用打字的方式提出请求。
- **叫它的名字。** 说“Heffy，打开浏览器”。全新安装时，首次运行的语音步骤里唤醒词选项默认已勾选，你可以当场取消勾选，也可以之后在 Settings > Voice 中关闭。在你完成这一步之前，什么都不会监听；没有连接大脑时，也什么都不会监听。监听期间，托盘图标上会显示一个红点，由你电脑上的一个小检测器等待名字出现，所以在你说出名字之前，任何内容都不会离开这台电脑。说“Heffy, stop”总能让它停下来。
- **看到它在做什么。** 屏幕上有一个小伙伴（纸飞机或纸箭头，也可以不要，随你选），它会显示 Heffy 是在听、在思考还是在操作，并指向它即将点击的位置。当某一步需要你同意时，它会就地询问。付款和密码需要你本人用鼠标点击，其他问题可以用语音回答。
- **决定它能做多少。** 全新安装时，设置会一次性征求你的同意，让 Heffy 在整个屏幕上行动（Drive，显示为 **Do it for me**）。同意这一次之后，Heffy 默认使用你真实的鼠标和键盘，只在危险操作前才询问：删除、发送或发布、付款、密码和银行卡资料、系统设置、安装、运行终端命令。在 Settings 中你仍然可以选择 Background（在你选定的一个应用里操作，同时你可以继续使用电脑的其他部分）、Dry-run（只显示它会点哪里，什么都不碰）或 Guide（只讲解和指示，从不动手）。
- **用你喜欢的模型。** 设置的第一步是连接大脑，Heffy 会先确认它能正常应答，再让你继续。它可以是你已经在付费的 ChatGPT 套餐（通过 Codex 应用登录），也可以是用你自己的密钥接入的 OpenRouter、OpenAI、Anthropic、Google Gemini、DeepSeek、Groq 或你自己的 OpenAI 兼容服务器，还可以是通过 Ollama 或 LM Studio 在你电脑上运行的模型，这种完全不需要密钥。
- **决定你的声音发往哪里。** 在 Settings > Voice 中，你可以一次性下载一个语音模型（Parakeet、适用于俄语的 GigaAM、Canary 或 Whisper），之后你的语音就直接在这台电脑上转成文字，不需要联网。你也可以用自己的密钥使用 Groq、AssemblyAI、Deepgram、Gemini 或 OpenAI，或者使用你自己的语音服务器。如果大脑用的是 DeepSeek，又没有其他语音密钥，就由 DeepSeek 用大脑的密钥把你的语音转成文字。
- **把它留在这台电脑上。** 在 Settings > Models 中，“Keep it on this PC”会下载一个小型视觉模型（Qwen3-VL 2B）和一个语音模型，合计约 2.2 GB，并让它们在你自己的电脑上运行，这样截图、你的声音和请求都不会离开这台电脑，断网也能用。Heffy 每次启动都会按固定的 SHA-256 哈希核对模型文件，并且只有在模型于示例截图上找到 Save 按钮后才切换到它。选择这个方案后，Heffy 不需要密钥，也不提供云端语音和 Live 模式。
- **简单命令不需要模型。** “Scroll down”“next tab”“zoom in”“click”“press Ctrl+C”“type ...”“open Notepad”“take a screenshot”（保存到剪贴板）和“label ...”（在指针旁做标注）会在你的电脑上直接识别，支持英语和其他十种语言，和别的一切一样经过相同的安全检查，不需要模型，也不用等待。说或输入“what can I say”就能看到它们。用几次之后，在面板里输入“save last 2 as search”把它们保存成 routine，之后用“run search”运行。
- **听到回答。** 回答会显示在屏幕上。如果你开启了语音回复，Heffy 还会用 Windows 的语音把回答读出来，按下说话快捷键或 Esc 就能让它停下。
- **回顾记录。** History（历史记录）会显示你提了什么要求、Heffy 做了什么。它只记录输入了多少个字符，从不记录文字本身。

## 它如何保护你

- **只在无法挽回的事情之前询问。** 删除、发送或发布、付款、输入密码或银行卡资料、修改系统设置、安装软件，以及在终端运行命令，都会等你说 Yes。付款和密码必须由你本人用鼠标点击，其他问题可以用语音回答。有些步骤即使你关闭了确认也一定会询问：用快捷键关闭应用、窗口或标签页（Alt+F4、Ctrl+W、Ctrl+F4、Ctrl+Q）；在终端、“运行”对话框（Run box）或任务管理器中输入任何内容；打开程序或脚本文件。
- **你随时都能让它停下。** 连按两次 Esc，一切都会停止。在 Drive 和 Dry-run 模式下，碰一下鼠标或键盘也会让它停下。
- **密码不会外泄。** Heffy 从不读取密码框里的内容。每张截图发出之前，它都会用 Windows UI Automation 检查屏幕，并把密码框涂黑。如果无法确定这类输入框的位置，它就干脆不发送那张截图。它每秒重新检查一次最前面的窗口，每 5 秒检查一次其他窗口，所以在两次检查之间新出现的输入框，在下一次检查之前可能会显露出来；而应用没有报告给 UI Automation 的输入框则不在保护范围内。如果你说话时连接断开，Heffy 会请你把请求再说一遍。
- **它不碰自己。** Heffy 从不在自己的窗口里点击或输入，而且除非你在 Settings 中允许，它自己的窗口不会出现在截图里。任务运行期间，任何人都无法修改那些会让 Heffy 变得不那么谨慎的设置，智能体本身也不行。要改的话，请先停止任务。
- **密钥留在 Windows 里。** 各服务商的密钥保存在 Windows Credential Manager（凭据管理器）中，只会交给 Heffy 启动的大脑。它们从不会被写进文件或日志。请注意，凭据管理器能防住其他 Windows 用户，但防不住你用自己账户运行的其他程序。
- **没有遥测。** Heffy 不会向我们发送任何东西。你的屏幕、你的声音以及你正在使用的应用中的文字，只会发给你选择的模型服务商；如果模型和语音模型都在你自己的电脑上，那么任何内容都不会离开这台电脑。

以下是各项内容的去向：

| 内容 | 何时 | 发给谁 |
|---|---|---|
| 你的屏幕截图（Background 模式下为单个应用的截图） | 每次模型规划下一步时 | 你选择的模型 |
| 你的语音 | 按住说话快捷键期间，或说出名字之后 | 你的语音转文字服务商（默认为 OpenAI）；如果使用本机上的语音模型，则不发给任何人 |
| 它正在操作的应用中按钮和输入框的名称 | 每次模型规划下一步时 | 你选择的模型 |

如果你发现安全问题，请按照 [SECURITY.md](../../SECURITY.md) 中的说明私下报告。

## Heffy 把数据存在哪里

设置位于 `%APPDATA%\Heffy`。历史记录、助手关于你所用应用的笔记（保留 30 天）以及日志位于 `%LOCALAPPDATA%\Heffy`。大脑把它的数据和下载的语音模型存放在 `%USERPROFILE%\.heffy`。密钥保存在凭据管理器中的 `dev.heffy.app` 下。

卸载会移除程序、开始菜单项以及 **Open Heffy when I sign in**（登录时打开 Heffy）选项。你的设置、历史记录和密钥会保留下来，以备你重新安装 Heffy。如果也想删除它们，请删除上面提到的文件夹，并在 Control Panel > Credential Manager > Windows Credentials（控制面板 > 凭据管理器 > Windows 凭据）中删除以 `dev.heffy.app/` 开头的条目。

## 命令行用法

安装程序还会把两个命令加入 PATH。`heffy-brain.cmd` 在你自己的电脑上启动一个大脑，`heffy-cli` 向它发送请求。应用内置的大脑只接受应用本身的连接，所以请为命令行单独启动一个：

```powershell
heffy-brain.cmd --port 8799
heffy-cli --brain ws://127.0.0.1:8799/v1/session --text "open Notepad"
```

除非你指定其他模式，否则 `heffy-cli` 以 Dry-run 模式运行。选项说明见 [`clients/windows/README.md`](../../clients/windows/README.md)。 桌面应用本身在设置中同意一次之后，默认就会在整个屏幕上行动。

## 它是如何组成的

![Heffy 架构：Windows 应用、内置的本地大脑和 Rust 客户端](../../docs/assets/drawn/architecture.webp)

Windows 应用（`heffy.exe`）在回环地址上运行一个内置的 Python 大脑，并通过同一个 WebSocket 协议与它通信。Rust 客户端负责截取屏幕、读取 UI Automation 并执行步骤；大脑负责规划、运行安全检查，并与你选择的模型和语音服务商通信。不会向我们发送任何内容。

[ARCHITECTURE.md](../../ARCHITECTURE.md) 里有组件、安全流程以及安装和更新的示意图，既有渲染好的图片，也有 Mermaid 源码。应用内部细节见 [`clients/windows-app/README.md`](../../clients/windows-app/README.md)，安装程序见 [`clients/windows/README.md`](../../clients/windows/README.md)。

## 自己构建

你需要 Windows 10 或 11 x64、带 MSVC 工具链的 [Rust](https://rustup.rs)、Windows SDK（它提供 `rc.exe`，用来把图标放进 exe）以及 Python 3.13。本机语音识别和唤醒词需要 Python 3.12 或 3.13，所以选 3.13 最稳妥。要构建安装包，还需要 PowerShell 7。

请把 Cargo 的输出放到一个路径较短的文件夹里，因为检出目录太深会触发 Windows 260 个字符的路径长度限制：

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

要构建安装包，请运行 `pwsh clients/windows/packaging/build-msi.ps1 -HostPython python`。它只构建文件，别的什么都不做：不签名、不上传，也不发布任何东西。

测试可以离线运行。它们使用假模型，从不触碰你真实的鼠标、键盘或设置：

```powershell
pip install -e ".[dev]"
pytest
cargo test --locked --manifest-path clients/Cargo.toml -p heffy-app -p heffy-windows
```

应用的整体结构见 [`clients/windows-app/README.md`](../../clients/windows-app/README.md)，安装包的构建方式见 [`clients/windows/README.md`](../../clients/windows/README.md)。提交 pull request 之前，请先阅读 [CONTRIBUTING.md](../../CONTRIBUTING.md)。

## 赞助与合作

Heffy 免费且开源。如果它对你有用，可以通过 GitHub Sponsors 赞助它的开发：<https://github.com/sponsors/arcticloud>。Heffy 欢迎赞助方和合作伙伴，请写信至 <nikpopovai@proton.me>。

## 许可证

MIT，见 [LICENSE](../../LICENSE)。安装包中附带的所有组件的许可证都在 [THIRD-PARTY-NOTICES.txt](../../clients/windows/packaging/THIRD-PARTY-NOTICES.txt) 中，应用里的 About > Open-source licences 打开的也是同一个文件。
