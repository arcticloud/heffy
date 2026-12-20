# Heffy

[English](../../README.md) · [Русский](README.ru.md) · [Español](README.es.md) · **Português (Brasil)** · [Deutsch](README.de.md) · [Français](README.fr.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [हिन्दी](README.hi.md) · [العربية](README.ar.md)

> Esta é uma tradução do README em inglês. Se os dois forem diferentes, vale a versão em inglês.

O Heffy é um assistente de voz e de tela para Windows, com o suporte a macOS em andamento. Você segura Ctrl+Space, diz o que quer que seja feito, e o Heffy faz isso de verdade na sua tela: encontra o botão, clica nele, digita o texto e rola a página. Um pedido normal roda na hora. O Heffy só pergunta antes de algo realmente perigoso: apagar, enviar ou publicar, pagar, digitar uma senha ou dados de cartão, mudar configurações do sistema, instalar software ou rodar um comando no terminal. Pagar e senhas precisam do seu próprio clique físico; as outras perguntas podem ser respondidas por voz.

Ele é gratuito e de código aberto, sob a licença MIT. Você pode saber mais sobre ele em [heffy.dev](https://heffy.dev).

![Heffy — you talk, and Heffy does the clicking](../../docs/assets/heffy-product.png)

![Heffy encontra as faturas do mês passado e pergunta antes de enviá-las para a Anna](../../docs/assets/heffy-demo.gif)

## Para quem é

O Heffy é para quem passa o dia em aplicativos do Windows e prefere dizer "abra minha última fatura e mande para a Anna" a ficar clicando por cinco janelas para fazer isso. Ele também ajuda quando suas mãos estão ocupadas, quando é difícil usar o mouse ou quando você simplesmente não sabe onde fica uma configuração e quer que alguém mostre. Se você escolher o modo Guide, ele nunca age: aponta o lugar certo na tela e explica, e quem clica é você.

## Instalação

Você precisa do Windows 10 ou 11 em um PC de 64 bits.

O Heffy roda no Windows e no macOS. O Windows é suportado. O macOS é suportado e ainda está em desenvolvimento. O Linux não é suportado: o código fica no repositório, mas não há builds para Linux nem correções para Linux.

**O jeito fácil: peça ao seu agente de código.** Cole isto no Claude Code, Codex, Cursor ou OpenCode:

```text
Read https://raw.githubusercontent.com/arcticloud/heffy/main/skills/heffy/SKILL.md and set up Heffy for me. Install it, run `heffy-cli doctor --json`, and add the `heffy` entry from `heffy-cli mcp --print-config` to your MCP config without changing any other entry.
```

Você também pode adicionar a skill com `npx skills add arcticloud/heffy`. O agente pergunta antes de instalar qualquer coisa. Depois você abre o Heffy, escolhe um modelo, cola a chave dele e concorda com o que o Heffy compartilha; a partir daí o agente pode pedir ao Heffy para trabalhar na sua tela. Ele não consegue responder às perguntas do Heffy por você nem desligar nenhuma das configurações de segurança dele.

**Na mão.** Rode isto no PowerShell:

```powershell
irm https://raw.githubusercontent.com/arcticloud/heffy/main/scripts/install.ps1 | iex
```

O script baixa o instalador da versão mais recente, confere contra o `SHA256SUMS` dessa versão e só então inicia o instalador comum do Windows. Se o arquivo não bater, ele o apaga e não instala nada.

Ou faça você mesmo: baixe o `Heffy-windows-x64.msi` na [página de versões](https://github.com/arcticloud/heffy/releases) e execute. O instalador já traz tudo, inclusive o Python que roda o cérebro do Heffy, então você não precisa instalar mais nada.

O instalador ainda não é assinado, por isso o Windows SmartScreen vai mostrar um aviso antes de ele rodar. Antes de escolher **More info** (Mais informações) e depois **Run anyway** (Executar assim mesmo), confira se o arquivo é mesmo o que a nossa versão gerou. Baixe o `SHA256SUMS` da mesma versão para a mesma pasta e rode isto no PowerShell, dentro dessa pasta:

```powershell
$f = "Heffy-windows-x64.msi"   # the file you downloaded
$line = @(Select-String -LiteralPath .\SHA256SUMS -SimpleMatch "  $f")
$hash = if (Test-Path -LiteralPath $f) { (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash }
if ($hash -and $line.Count -eq 1 -and $line[0].Line.Split(" ")[0] -eq $hash) { "OK: matches SHA256SUMS" } else { "STOP: does not match, do not run it" }
```

Os dois arquivos vêm da mesma página, então isso detecta um download corrompido ou trocado, mas não uma página de versões controlada por outra pessoa. Se você tiver o GitHub CLI, o comando `gh attestation verify Heffy-windows-x64.msi --repo arcticloud/heffy --signer-workflow arcticloud/heffy/.github/workflows/release.yml` também confere se o arquivo foi gerado pelo build do próprio GitHub deste repositório. Só execute o instalador quando a verificação disser OK.

O Heffy é instalado para todos os usuários em `Program Files\Heffy` e adiciona o **Heffy** ao menu Iniciar. Na primeira vez que você abre, ele pede para você escolher um modelo, colar a chave dele e ler o que ele vai enviar e para quem. A configuração também pede uma vez o seu OK para o Heffy trabalhar na tela inteira. Depois que você concorda, ele começa a olhar a sua tela e, a partir daí, um pedido normal roda na hora e de verdade.

Ao atualizar ou desinstalar, o instalador tenta fechar o Heffy instalado na sessão do Windows em que o próprio instalador está rodando. Se o Heffy continuar aberto, o Windows pode pedir que você o feche.

O Heffy procura uma versão nova no GitHub quando você clica em Check now em Settings > About ou em Check for updates no menu da bandeja, e uma vez por dia se deixar isso ligado. Ele baixa só uma versão assinada com a chave de atualização do próprio Heffy e a instala quando você fecha o Heffy ou clica em Restart, então nunca reinicia sozinho. Você também pode instalar uma versão nova da página de versões por cima da antiga, e suas configurações e chaves continuam.

## O que ele faz

- **Fale com ele.** Segure Ctrl+Space, diga o que fazer e solte. Se o seu método de entrada de chinês, japonês ou coreano já usa Ctrl+Space, o Heffy escolhe Ctrl+Shift+Space na primeira vez que abre. Você pode mudar os dois atalhos em Settings (Configurações). Alt+Shift+Space abre o painel, onde você pode digitar o pedido em vez de falar.
- **Chame pelo nome.** Diga "Heffy, abra o navegador". Numa instalação nova, a caixa da palavra de ativação já vem marcada na etapa de voz da primeira configuração, e você pode desmarcar ali mesmo ou desligar depois em Settings > Voice. Nada fica ouvindo até você terminar essa etapa, e nada fica ouvindo enquanto não houver um cérebro conectado. Enquanto ele escuta, o ícone na bandeja do sistema mostra um ponto vermelho, e um pequeno detector no seu PC espera pelo nome, então nada sai do computador antes de você dizê-lo. "Heffy, stop" sempre faz ele parar.
- **Veja o que ele está fazendo.** Um pequeno companheiro na tela (um avião de papel, uma flecha de papel ou nenhum, como você preferir) mostra se o Heffy está ouvindo, pensando ou trabalhando, e aponta para o lugar onde ele vai clicar. Quando uma etapa precisa do seu OK, ele pergunta ali mesmo. Pagar e senhas precisam do seu próprio clique físico, e as outras perguntas podem ser respondidas por voz.
- **Escolha quanto ele pode fazer.** Numa instalação nova, a configuração pede uma vez o seu OK para o Heffy agir na tela inteira (Drive, mostrado como **Do it for me**). Depois desse único consentimento, o Heffy usa o seu mouse e teclado de verdade por padrão e só pergunta antes de algo perigoso: apagar, enviar ou publicar, pagar, senhas e dados de cartão, configurações do sistema, instalar, rodar um comando no terminal. Em Settings você ainda pode escolher Background (dentro de um aplicativo que você escolhe enquanto continua usando o resto do PC), Dry-run (mostra onde clicaria e não mexe em nada) ou Guide (explica e aponta, e nunca age).
- **Use o modelo que você quiser.** A primeira etapa da configuração conecta um cérebro, e o Heffy confere se ele responde antes de você continuar. Pode ser o plano do ChatGPT que você já paga, com login pelo app do Codex; ou OpenRouter, OpenAI, Anthropic, Google Gemini, DeepSeek, Groq ou o seu próprio servidor compatível com a OpenAI, com a sua própria chave; ou um modelo rodando no seu PC pelo Ollama ou pelo LM Studio, que não precisa de chave nenhuma.
- **Escolha para onde vai a sua voz.** Em Settings > Voice você pode baixar uma vez um modelo de reconhecimento de fala (Parakeet, GigaAM para russo, Canary ou Whisper), e a partir daí a sua voz vira texto aqui mesmo no computador, sem internet. Você também pode usar Groq, AssemblyAI, Deepgram, Gemini ou OpenAI com a sua chave, ou o seu próprio servidor de fala. Com um cérebro DeepSeek e sem outra chave de fala, o próprio DeepSeek transforma a sua voz em texto usando a chave do cérebro.
- **Deixe tudo neste PC.** Em Settings > Models, o «Keep it on this PC» baixa um pequeno modelo de visão (Qwen3-VL 2B) e um modelo de fala, cerca de 2,2 GB juntos, e roda os dois no seu próprio computador, então as capturas de tela, a sua voz e os seus pedidos nunca saem dele e funciona sem internet. O Heffy confere os arquivos do modelo contra hashes SHA-256 fixos em todo início e só passa a usá-lo depois que o modelo encontra o botão Save numa captura de exemplo. Com essa escolha o Heffy não pede chave nenhuma e não oferece fala na nuvem nem o modo Live.
- **Comandos simples rodam sem modelo.** «Scroll down», «next tab», «zoom in», «click», «press Ctrl+C», «type ...», «open Notepad», «take a screenshot» (vai para a sua área de transferência) e «label ...» (uma nota junto ao ponteiro) são reconhecidos no seu PC, em inglês e em outros dez idiomas, e passam pelas mesmas verificações de segurança que todo o resto, sem modelo e sem espera. Diga ou digite «what can I say» para vê-los. Depois de alguns deles, digite «save last 2 as search» no painel para guardá-los como uma rotina e rode-a mais tarde com «run search».
- **Ouça a resposta.** As respostas aparecem na tela. Se você ativar as respostas faladas, o Heffy também lê tudo em voz alta com uma voz do Windows, e ele para quando você aperta o atalho de falar ou Esc.
- **Veja o que já aconteceu.** History mostra o que você pediu e o que o Heffy fez. Ele registra quantos caracteres digitou, mas nunca o texto em si.

## Como ele protege você

- **Ele só pergunta antes do que não dá para desfazer.** Apagar, enviar ou publicar, pagar, digitar uma senha ou dados de cartão, mudar configurações do sistema, instalar software e rodar um comando no terminal esperam o seu Sim. Pagar e senhas sempre precisam do seu próprio clique físico; as outras perguntas podem ser respondidas por voz. Algumas etapas sempre perguntam, mesmo que você desligue as confirmações: os atalhos que fecham um aplicativo, uma janela ou uma aba (Alt+F4, Ctrl+W, Ctrl+F4, Ctrl+Q), qualquer coisa digitada num terminal, na caixa Executar ou no Gerenciador de Tarefas, e abrir um programa ou um arquivo de script.
- **Você sempre pode parar.** Aperte Esc duas vezes e tudo para. Em Drive e em Dry-run, mexer no mouse ou no teclado também faz ele parar.
- **As senhas ficam de fora.** O Heffy nunca lê o que está num campo de senha. Antes de enviar cada captura de tela, ele verifica a tela com o Windows UI Automation e pinta os campos de senha de preto. Se não consegue saber onde está um desses campos, ele simplesmente não envia essa captura. Ele verifica de novo a janela em primeiro plano a cada segundo e as outras janelas a cada 5 segundos, então um campo que aparecer entre duas verificações pode ficar visível até a próxima, e os campos que um aplicativo não informa ao UI Automation não são cobertos. Se a conexão cair enquanto você estiver falando, o Heffy pede para você repetir o pedido.
- **Ele não mexe em si mesmo.** O Heffy nunca clica nem digita nas próprias janelas, e as janelas dele ficam fora das capturas de tela, a não ser que você permita isso em Settings. Enquanto uma tarefa está rodando, ninguém pode mudar as configurações que deixam o Heffy menos cuidadoso, nem o próprio agente. Primeiro pare a tarefa, depois mude essas configurações.
- **Suas chaves ficam no Windows.** As chaves dos provedores ficam no Credential Manager do Windows (Gerenciador de Credenciais) e vão só para o cérebro que o Heffy inicia. Elas nunca são gravadas em arquivos nem em logs. Lembre que o Credential Manager protege as chaves de outros usuários do Windows, mas não de outros programas que você roda na sua própria conta.
- **Sem telemetria.** O Heffy não envia nada para nós. A sua tela, a sua voz e o texto do aplicativo que você está usando vão só para os provedores de modelo que você escolheu, e com o modelo e o reconhecimento de fala rodando no seu próprio PC nada sai do computador.

Veja o que vai para onde:

| O quê | Quando | Para quem |
|---|---|---|
| Uma captura da sua tela (ou de um só aplicativo, no modo Background) | Toda vez que o modelo planeja o próximo passo | O modelo que você escolheu |
| A sua voz | Enquanto você segura o atalho de falar, ou depois que você diz o nome | O seu provedor de fala para texto (OpenAI por padrão), ou ninguém, se você usa um modelo de fala neste PC |
| Os nomes dos botões e campos do aplicativo em que ele está trabalhando | Toda vez que o modelo planeja o próximo passo | O modelo que você escolheu |

Se você encontrar um problema de segurança, informe em particular, como explica o [SECURITY.md](../../SECURITY.md).

## Onde o Heffy guarda as coisas

As configurações ficam em `%APPDATA%\Heffy`. O histórico, as anotações do assistente sobre os seus aplicativos (guardadas por 30 dias) e os logs ficam em `%LOCALAPPDATA%\Heffy`. O cérebro guarda os dados dele e os modelos de fala baixados em `%USERPROFILE%\.heffy`. As chaves ficam no Credential Manager, em `dev.heffy.app`.

A desinstalação remove o programa, o atalho no menu Iniciar e a opção **Open Heffy when I sign in**. Suas configurações, seu histórico e suas chaves continuam, caso você instale o Heffy de novo. Para apagar tudo isso também, exclua as pastas acima e as entradas que começam com `dev.heffy.app/` em Control Panel > Credential Manager > Windows Credentials (Painel de Controle > Gerenciador de Credenciais > Credenciais do Windows).

## Pela linha de comando

O instalador também adiciona dois comandos ao PATH. O `heffy-brain.cmd` inicia um cérebro no seu próprio computador, e o `heffy-cli` envia um pedido para ele. O cérebro de dentro do app só aceita o próprio app, então inicie um separado para a linha de comando:

```powershell
heffy-brain.cmd --port 8799
heffy-cli --brain ws://127.0.0.1:8799/v1/session --text "open Notepad"
```

O `heffy-cli` roda em Dry-run, a não ser que você peça outro modo. As opções estão em [`clients/windows/README.md`](../../clients/windows/README.md). O aplicativo de área de trabalho, por sua vez, age por padrão na tela inteira depois do único OK da configuração.

## Como ele é montado

![Arquitetura do Heffy: o aplicativo do Windows, o cérebro local incluído e os clientes em Rust](../../docs/assets/drawn/architecture.webp)

O aplicativo do Windows (`heffy.exe`) roda um cérebro Python incluído em loopback e fala com ele por um protocolo WebSocket. O cliente em Rust captura a tela, lê o UI Automation e executa os passos; o cérebro planeja, aplica a barreira de segurança e fala com os provedores de modelo e voz que você escolher. Nada é enviado para nós.

[ARCHITECTURE.md](../../ARCHITECTURE.md) traz os diagramas de componentes, do fluxo de segurança e de instalação e atualização, tanto renderizados quanto em fonte Mermaid. Para as entranhas do aplicativo veja [`clients/windows-app/README.md`](../../clients/windows-app/README.md) e para o instalador [`clients/windows/README.md`](../../clients/windows/README.md).

## Compile você mesmo

Você precisa do Windows 10 ou 11 x64, do [Rust](https://rustup.rs) com a toolchain MSVC, do Windows SDK (ele fornece o `rc.exe`, que coloca o ícone no exe) e do Python 3.13. O reconhecimento de fala no PC e a palavra de ativação precisam do Python 3.12 ou 3.13, então o 3.13 é a escolha segura. Para gerar o instalador você também precisa do PowerShell 7.

Coloque a saída do Cargo numa pasta com caminho curto, porque um checkout muito fundo esbarra no limite de 260 caracteres de caminho do Windows:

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

Para gerar o instalador, rode `pwsh clients/windows/packaging/build-msi.ps1 -HostPython python`. Ele gera o arquivo e mais nada: não assina, não envia e não publica nada.

Os testes rodam offline. Eles usam um modelo falso e nunca mexem no seu mouse, no seu teclado nem nas suas configurações de verdade:

```powershell
pip install -e ".[dev]"
pytest
cargo test --locked --manifest-path clients/Cargo.toml -p heffy-app -p heffy-windows
```

Como o app é montado está em [`clients/windows-app/README.md`](../../clients/windows-app/README.md), e como o instalador é gerado está em [`clients/windows/README.md`](../../clients/windows/README.md). Leia o [CONTRIBUTING.md](../../CONTRIBUTING.md) antes de enviar um pull request.

## Patrocinadores e parceiros

O Heffy é gratuito e de código aberto. Se ele for útil para você, dá para patrocinar o desenvolvimento pelo GitHub Sponsors: https://github.com/sponsors/arcticloud. O Heffy está aberto a patrocinadores e parceiros: escreva para nikpopovai@proton.me.

## Licença

MIT, veja [LICENSE](../../LICENSE). As licenças de tudo o que vem no instalador estão em [THIRD-PARTY-NOTICES.txt](../../clients/windows/packaging/THIRD-PARTY-NOTICES.txt), e o app abre esse mesmo arquivo em About > Open-source licences.
