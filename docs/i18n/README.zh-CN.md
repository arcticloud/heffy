<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/title-phone.webp">
    <img src="../../docs/assets/readme/title.webp" width="100%" alt="Heffy。你来说，它来点。免费的 Windows 语音助手。">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/hero-phone.webp">
    <img src="../../docs/assets/readme/hero.webp" width="100%" alt="在动态演示中，你说“Heffy，找到上个月的发票并发邮件给 Anna”。Heffy 选中三个文件，把它们添加到新邮件的附件里，并在发送前问：“要把邮件发给 Anna 吗？”">
  </picture>
</p>

<p align="center">
  <a href="https://github.com/arcticloud/heffy/releases/latest/download/Heffy-windows-x64.msi"><img src="../../docs/assets/readme/btn-get.webp" height="52" alt="下载 Windows 版"></a>
  <a href="#它能做什么"><img src="../../docs/assets/readme/btn-what.webp" height="52" alt="它能做什么？"></a>
  <a href="#它安全吗"><img src="../../docs/assets/readme/btn-safe.webp" height="52" alt="它安全吗？"></a>
</p>

<p align="center">
  <strong>把你想做的事说出来，或者打字告诉它，Heffy 就会在你的 Windows 应用里替你点击和输入。</strong><br>
  Heffy 目前还是早期版本，我们正在公开开发。如果它卡住了，请到 <a href="https://github.com/arcticloud/heffy/issues">Issues</a> 告诉我们。
</p>

[English](../../README.md) · [Русский](README.ru.md) · [Español](README.es.md) · [Português (Brasil)](README.pt-BR.md) · [Deutsch](README.de.md) · [Français](README.fr.md) · **简体中文** · [日本語](README.ja.md) · [한국어](README.ko.md) · [हिन्दी](README.hi.md) · [العربية](README.ar.md)

> 本文译自英文 README，两者不一致时以英文版为准。

## 它能做什么？

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/bento1-phone.webp">
    <img src="../../docs/assets/readme/bento1.webp" width="100%" alt="叫一次它的名字就可以接着说：“Heffy，打开 Edge”，然后说“新建标签页”，再说“打开 Pinterest”。它能按名称打开应用和网站，比如你说“Heffy，打开浏览器”。你说出按钮的名字，它就会去点，比如保存对话框里的“导出为 PDF”。">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/bento2-phone.webp">
    <img src="../../docs/assets/readme/bento2.webp" width="100%" alt="在后台模式下，Heffy 可以在 Excel 里添加图表，同时你照常在 Word 里打字。它会跟着你切换到第二块显示器。像“向下滚动”这样的快捷指令支持 11 种语言，不需要模型就能在你的电脑上运行。">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/bento3-phone.webp">
    <img src="../../docs/assets/readme/bento3.webp" width="100%" alt="Heffy 支持 OpenAI、Claude、Gemini、DeepSeek 和 OpenRouter 的模型，也支持 Ollama、LM Studio 以及你电脑本地的模型。你可以从九个伙伴中选一个，也可以不选。">
  </picture>
</p>

你可以在 [20 个请求示例](../../docs/guide/what-heffy-can-do.md)里看到更多可以让它做的事。

## 它安全吗？

打开、点击、滚动和输入这类日常操作，Heffy 会直接执行。如果某一步可能带来损失，它会先停下来问你：

- 删除、发送或发布内容；
- 付款，或者输入密码或银行卡信息；
- 更改系统设置或安装软件；
- 运行终端命令。

通常你可以直接开口回答。涉及付款和密码的操作，始终需要你亲自点击。任何时候，**快速连按两下 Esc 就能停止 Heffy**。

Heffy 有时会看错屏幕内容，所以在同意发送邮件前，请先核对收件人和附件。完整规则以及私下报告问题的方法见 [SECURITY.md](../../SECURITY.md)。

## 哪些数据会离开我的电脑？

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/privacy-phone.webp">
    <img src="../../docs/assets/readme/privacy.webp" width="100%" alt="两份清单。留在你电脑上的有：唤醒词监听、存在 Windows 凭据管理器里的 API 密钥、快捷指令、设置和日志。发给你所选模型的有：你的请求、屏幕截图、应用中的文字、按钮名称，以及使用云端语音时你的语音。">
  </picture>
</p>

使用云端模型时，你的请求、屏幕截图、应用里的文字和按钮名称会发给你选定的服务商。如果你开启了记忆功能，最近任务的摘要也可能一起发送。如果你选用了云端安全检查服务，它也会收到准备执行的操作和一张截图。云端语音会把你的音频发送给语音转文字服务。

选择 **Keep it on this PC**（保留在这台电脑上）时，只要模型下载完，屏幕分析、语音和步骤规划都会留在你的电脑上。你的其他应用仍会照常工作，所以你发出的邮件依然会送达收件人。

如果你只想让 Heffy 看到一个窗口，就选 **Private mode: one app**（隐私模式：仅限单个应用）。凡是 Windows 标出来的密码框，它都会涂黑，不过有些应用并没有标注自己的密码框。你的 API 密钥保存在 Windows 凭据管理器中，崩溃报告默认关闭，除非你主动打开。更多细节见[安全与隐私](../../docs/guide/safety.md)。

## 如何安装？

你需要一台运行 64 位 Windows 10 或 11 的电脑。在 PowerShell 中运行这一行命令：

```powershell
irm https://raw.githubusercontent.com/arcticloud/heffy/main/scripts/install.ps1 | iex
```

这个[脚本](../../scripts/install.ps1)会下载最新版安装程序，校验它的 SHA-256 哈希值，然后启动 Windows Installer。安装程序内自带 Python。你也可以自己下载 [Heffy-windows-x64.msi](https://github.com/arcticloud/heffy/releases/latest/download/Heffy-windows-x64.msi)。

<details>
<summary>手动校验 MSI</summary>

把 [SHA256SUMS](https://github.com/arcticloud/heffy/releases/latest/download/SHA256SUMS) 下载到和 MSI 同一个文件夹里，并在该文件夹中运行下面的命令。只有校验输出 `OK` 时，才打开 MSI。

```powershell
$f = "Heffy-windows-x64.msi"
$line = @(Select-String -LiteralPath .\SHA256SUMS -SimpleMatch "  $f")
$hash = if (Test-Path -LiteralPath $f) { (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash }
if ($hash -and $line.Count -eq 1 -and $line[0].Line.Split(" ")[0] -eq $hash) { "OK: matches SHA256SUMS" } else { "STOP: does not match, do not run it" }
```

这个 MSI 还没有签名，因此 SmartScreen 可能会提示发布者未知。确认哈希值一致后，先选 **More info**（更多信息），再选 **Run anyway**（仍要运行）。

你也可以用 GitHub CLI 查看是哪个工作流构建了这个文件：

```powershell
gh attestation verify Heffy-windows-x64.msi --repo arcticloud/heffy --signer-workflow arcticloud/heffy/.github/workflows/release.yml
```

</details>

Heffy 还有独立的 [macOS 应用](../../app/)和 [Linux 客户端预览版](../../clients/README.md#linux-client)。

### 花一分钟试试

在初始设置中选一个模型，选择 **Do it for me**（帮我操作），再开启唤醒词监听。然后试试下面几步：

1. 说“**Heffy，打开记事本**”。不用你动手点，记事本就会打开。
2. 点一下空白的记事本，按住 **Ctrl+Space**，说“**输入你好**”然后松手。文字就会出现。
3. 按住同样的按键，说“**撤销**”，文字就没了。

你也可以在 Heffy 的面板里输入请求。其余内容都在[入门指南](../../docs/guide/getting-started.md)里，遇到问题时可以查看[故障排查](../../docs/guide/troubleshooting.md)。

## 工作原理

这个 Windows 应用使用 Rust 编写，会在你的电脑上启动一个 Python 进程。该进程会调用你选择的模型来规划每一步操作，并在应用点击或输入之前先做检查。你也可以通过 Heffy 的 [CLI 和 MCP 服务器](../../skills/heffy/SKILL.md)，在你的编程智能体中完成配置。

<details>
<summary>各部分如何连接，以及如何检查更新</summary>

```mermaid
flowchart TD
  W[Windows app] --> C[Rust client core]
  C <--> B[Local Python brain]
  C <--> I[Windows capture and input]
  L[Rust CLI clients] <--> B
  B <--> M[Local models]
  B <-->|If selected| P[Cloud model and speech providers]
```

这两个进程通过本地 WebSocket（路径为 `/v1/session`）通信。如果你没有关闭自动更新检查，Heffy 每天会检查一次更新。安装更新前，它会校验已签名的清单、版本号以及下载文件的 SHA-256 哈希值。只要校验不通过，更新就不会安装。详情见[发布更新](../../docs/releasing-updates.md)。

[Windows 应用](../../clients/windows-app/README.md) · [Rust 客户端](../../clients/README.md) · [Python 大脑](../../src/heffy/) · [协议](../../protocol/)

</details>

## 从源码构建

在 Windows x64 上，安装 Python 3.13、带 MSVC 工具链的 Rust、Visual Studio C++ Build Tools 和 Windows SDK。选一个路径较短的文件夹，然后运行：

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

安装包的构建说明见[构建 MSI](../../clients/windows/README.md)。如果你想提交修复或提出想法，可以从 [CONTRIBUTING.md](../../CONTRIBUTING.md) 开始。

## 想帮助 Heffy 成长吗？

**Heffy 免费且开源，我们也希望能一直保持这样。** 如果贵公司愿意支持这个项目、基于它共同开发功能，或者需要适合自己团队使用的版本，我们很乐意聊聊。

<p align="center">
  <a href="https://go.cloudroom.dev/ua5012bd06" rel="sponsored noopener"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/cloudroom-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/cloudroom.webp" width="99%" alt="使用 Cloudroom 构建：负责编写 Heffy 代码的智能体就运行在 Cloudroom 中，支持开源云端智能体，以及任意模型、任意代理框架和任意订阅。试试 Cloudroom。"></picture></a>
</p>

<p align="center">
  <a href="mailto:nikpopovai@proton.me"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/your-logo-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/your-logo.webp" width="99%" alt="这里预留了你的标志位：这个位置正空着。支持这个项目，你的标志就会直接显示在页面的这里。联系我们。"></picture></a>
</p>

### Heffy 作者的其他作品

<p align="center">
  <a href="https://nikpopov.com"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/nik-popov-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/nik-popov.webp" width="49%" alt="由 Nik Popov (@nikpopov.ai) 打造，他开发了 Heffy 及其他 AI 工具。访问 nikpopov.com。"></picture></a>
  <a href="https://www.skool.com/gridme-ai-animation-2d-3d-2127"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/gridme-club-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/gridme-club.webp" width="49%" alt="Skool 上的 GridMe：用 AI 制作动画视频，内置 90 多种适用于 Claude、ChatGPT 和 Gemini 的现成风格。前 7 天免费，之后每月 $39。加入 GridMe。"></picture></a>
</p>

### 作者的新作品

<p align="center">
  <a href="https://nikpopov.com/editing"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/gridme-edit.webp" width="270"><img src="../../docs/assets/readme/partners/gridme-edit.webp" width="32.5%" alt="GridMe Edit，$87：你负责出镜拍摄，你的 AI 智能体负责剪辑视频。获取 GridMe Edit。"></picture></a>
  <a href="https://nikpopov.com/ai-double"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/ai-double.webp" width="270"><img src="../../docs/assets/readme/partners/ai-double.webp" width="32.5%" alt="你的 AI 分身，$67：只需拍摄自己一次，之后你写下什么，分身就会照着说什么。查看 AI 分身。"></picture></a>
  <a href="https://dmtrigger.app"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/dm-trigger.webp" width="270"><img src="../../docs/assets/readme/partners/dm-trigger.webp" width="32.5%" alt="DM Trigger，免费：一款运行在你自己服务器上的开源工具，可替代 Instagram 上的 ManyChat。打开 DM Trigger。"></picture></a>
</p>

<p align="center">
  <a href="https://nikpopov.com/3d"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/gridme-3d-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/gridme-3d.webp" width="49%" alt="GridMe 3D，$147：教你的 AI 智能体在 Blender 里制作 3D 视频。获取 GridMe 3D。"></picture></a>
  <a href="https://nikpopov.com/content-factory"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/content-factory-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/content-factory.webp" width="49%" alt="Content Factory，$297：它可以找选题、写脚本、制作 Reels 并发布。查看 Content Factory。"></picture></a>
</p>

<p align="center">
  <picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/waitlist-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/waitlist.webp" width="99%" alt="一门 Vibe Coding 课程正在筹备中，即将推出。加入候补名单，即可获赠一份安全技能包。"></picture>
</p>

**一起做点什么。** 如果你希望 Heffy 能操作你的应用或服务，我们可以把它们对接起来。

**团队专属版本。** 如果你的团队有自己常用的应用和内部规则，我们可以按你们的要求配置好 Heffy。

赞助、合作与定制开发请联系： [nikpopovai@proton.me](mailto:nikpopovai@proton.me)

如果 Heffy 对你有帮助，也可以[在 GitHub 上赞助它](https://github.com/sponsors/arcticloud)。

感谢 [Walid Boulanouar](https://github.com/walidboulanouar) 以及构建原项目的各位贡献者。

## 许可证

[MIT](../../LICENSE) · [第三方声明](../../clients/windows/packaging/THIRD-PARTY-NOTICES.txt)
