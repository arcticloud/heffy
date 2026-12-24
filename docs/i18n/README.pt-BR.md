<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/title-phone.webp">
    <img src="../../docs/assets/readme/title.webp" width="100%" alt="Heffy. Você fala, e ele clica. Um agente de voz gratuito para Windows.">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/hero-phone.webp">
    <img src="../../docs/assets/readme/hero.webp" width="100%" alt="Em uma demonstração animada, você diz “Heffy, encontre as faturas do mês passado e envie por e-mail para a Anna”. O Heffy seleciona três arquivos, anexa os três a um novo e-mail e pergunta “Enviar o e-mail para a Anna?” antes de enviar.">
  </picture>
</p>

<p align="center">
  <a href="https://github.com/arcticloud/heffy/releases/latest/download/Heffy-windows-x64.msi"><img src="../../docs/assets/readme/btn-get.webp" height="52" alt="Baixar para Windows"></a>
  <a href="#o-que-ele-pode-fazer"><img src="../../docs/assets/readme/btn-what.webp" height="52" alt="O que ele pode fazer?"></a>
  <a href="#é-seguro"><img src="../../docs/assets/readme/btn-safe.webp" height="52" alt="É seguro?"></a>
</p>

<p align="center">
  <strong>Você fala ou escreve o que quer, e o Heffy clica e digita por você nos seus aplicativos do Windows.</strong><br>
  O Heffy está em versão inicial e estamos desenvolvendo o projeto de forma aberta. Se ele travar, por favor, nos avise em <a href="https://github.com/arcticloud/heffy/issues">Issues</a>.
</p>

[English](../../README.md) · [Русский](README.ru.md) · [Español](README.es.md) · **Português (Brasil)** · [Deutsch](README.de.md) · [Français](README.fr.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [हिन्दी](README.hi.md) · [العربية](README.ar.md)

> Esta é uma tradução do README em inglês. Se os dois forem diferentes, vale a versão em inglês.

## O que ele pode fazer?

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/bento1-phone.webp">
    <img src="../../docs/assets/readme/bento1.webp" width="100%" alt="Diga o nome dele uma vez e continue falando: “Heffy, abra o Edge”, depois “nova aba”, depois “abra o Pinterest”. Ele abre aplicativos e sites pelo nome, por exemplo, quando você diz “Heffy, abra o navegador”. Também clica no botão que você pedir, como “Exportar como PDF” em uma janela para salvar.">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/bento2-phone.webp">
    <img src="../../docs/assets/readme/bento2.webp" width="100%" alt="No modo em segundo plano, o Heffy adiciona um gráfico no Excel enquanto você continua digitando no Word. Ele acompanha você até o segundo monitor. Comandos rápidos como “role para baixo” funcionam em 11 idiomas e rodam no seu PC sem precisar de modelo.">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/bento3-phone.webp">
    <img src="../../docs/assets/readme/bento3.webp" width="100%" alt="O Heffy funciona com modelos de OpenAI, Claude, Gemini, DeepSeek e OpenRouter, ou com Ollama, LM Studio e modelos no seu próprio PC. Você escolhe um entre nove companheiros, ou nenhum.">
  </picture>
</p>

Você encontra mais coisas para pedir em [20 exemplos de pedidos](../../docs/guide/what-heffy-can-do.md).

## É seguro?

O Heffy faz coisas comuns na hora, como abrir, clicar, rolar a tela e digitar. Ele para e pergunta antes quando algum passo pode trazer prejuízo:

- apagar, enviar ou publicar,
- pagar, ou digitar uma senha ou dados de cartão,
- mudar configurações do sistema ou instalar programas,
- executar um comando no terminal.

Muitas vezes você pode responder em voz alta. Pagamentos e senhas sempre exigem o seu próprio clique. **Aperte Esc duas vezes rápido para parar o Heffy** a qualquer momento.

O Heffy pode interpretar mal uma tela, então confira o destinatário e os anexos antes de confirmar um e-mail. As regras completas e como relatar um problema de forma privada estão em [SECURITY.md](../../SECURITY.md).

## O que sai do meu PC?

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/privacy-phone.webp">
    <img src="../../docs/assets/readme/privacy.webp" width="100%" alt="Duas listas. No seu PC ficam a escuta pelo nome dele, suas chaves de API no Gerenciador de Credenciais do Windows, comandos rápidos, configurações e logs. Para o modelo que você escolheu vão o seu pedido, capturas de tela, textos dos aplicativos, nomes dos botões e, com voz na nuvem, a sua voz.">
  </picture>
</p>

Com um modelo na nuvem, o seu pedido, as capturas de tela, os textos dos aplicativos e os nomes dos botões são enviados para o provedor que você escolheu. Se você ativar a memória, um resumo das tarefas recentes pode ir junto. Se você escolher um verificador de segurança na nuvem, ele também recebe a ação proposta e uma captura de tela. O reconhecimento de voz na nuvem envia o seu áudio para o serviço de transcrição.

Com **Keep it on this PC** (Manter neste PC), a análise de tela, a voz e o planejamento ficam no seu computador depois que os modelos são baixados. Os seus outros aplicativos continuam funcionando normalmente, então um e-mail que você enviar ainda chega ao destinatário.

Se você quiser que o Heffy veja apenas uma janela, escolha **Private mode: one app** (Modo privado: um aplicativo). Ele cobre de preto os campos de senha que o Windows indica, embora alguns aplicativos não marquem os seus. Suas chaves de API ficam no Gerenciador de Credenciais do Windows, e os relatórios de falha ficam desativados até você ativá-los. Há mais detalhes em [Segurança e privacidade](../../docs/guide/safety.md).

## Como instalar?

Você precisa do Windows 10 ou 11 em um PC de 64 bits. Execute esta linha no PowerShell:

```powershell
irm https://raw.githubusercontent.com/arcticloud/heffy/main/scripts/install.ps1 | iex
```

O [script](../../scripts/install.ps1) baixa o instalador mais recente, verifica o hash SHA-256 e depois inicia o Windows Installer. O Python já vem junto. Você também pode baixar o [Heffy-windows-x64.msi](https://github.com/arcticloud/heffy/releases/latest/download/Heffy-windows-x64.msi) por conta própria.

<details>
<summary>Verificar o MSI manualmente</summary>

Baixe o [SHA256SUMS](https://github.com/arcticloud/heffy/releases/latest/download/SHA256SUMS) na mesma pasta do MSI e execute este comando nela. Só abra o MSI se a verificação mostrar `OK`.

```powershell
$f = "Heffy-windows-x64.msi"
$line = @(Select-String -LiteralPath .\SHA256SUMS -SimpleMatch "  $f")
$hash = if (Test-Path -LiteralPath $f) { (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash }
if ($hash -and $line.Count -eq 1 -and $line[0].Line.Split(" ")[0] -eq $hash) { "OK: matches SHA256SUMS" } else { "STOP: does not match, do not run it" }
```

O MSI ainda não está assinado, então o SmartScreen pode avisar sobre um fornecedor desconhecido. Quando o hash bater, escolha **More info** (Mais informações) e depois **Run anyway** (Executar assim mesmo).

Você também pode conferir pelo GitHub CLI qual workflow gerou o arquivo:

```powershell
gh attestation verify Heffy-windows-x64.msi --repo arcticloud/heffy --signer-workflow arcticloud/heffy/.github/workflows/release.yml
```

</details>

O Heffy também tem um [aplicativo para macOS](../../app/) separado e uma [prévia do cliente para Linux](../../clients/README.md#linux-client).

### Teste em um minuto

Na configuração inicial, você escolhe um modelo, seleciona **Do it for me** (Faça por mim) e ativa a escuta pelo nome. Depois, teste isto:

1. Diga **“Heffy, abra o bloco de notas”**. O Bloco de Notas abre sem você precisar clicar.
2. Clique na nota em branco, segure **Ctrl+Espaço**, diga **“digite olá”** e solte. A palavra aparece.
3. Segure as mesmas teclas e diga **“desfazer”**, e a palavra some.

Você também pode digitar um pedido no painel do Heffy. O [guia de primeiros passos](../../docs/guide/getting-started.md) explica o resto, e [Solução de problemas](../../docs/guide/troubleshooting.md) ajuda quando algo dá errado.

## Por baixo dos panos

O aplicativo para Windows é escrito em Rust e inicia um processo Python no seu PC. Esse processo planeja cada passo com o modelo que você escolheu e verifica a ação antes de o aplicativo clicar ou digitar. Você também pode configurar o Heffy pelo seu agente de programação usando a [CLI e o servidor MCP](../../skills/heffy/SKILL.md).

<details>
<summary>Como as partes se conectam e como as atualizações são verificadas</summary>

```mermaid
flowchart TD
  W[Windows app] --> C[Rust client core]
  C <--> B[Local Python brain]
  C <--> I[Windows capture and input]
  L[Rust CLI clients] <--> B
  B <--> M[Local models]
  B <-->|If selected| P[Cloud model and speech providers]
```

Os dois processos conversam por um WebSocket local em `/v1/session`. O Heffy procura atualizações uma vez por dia se você deixar essa opção ativada. Antes de instalar uma atualização, ele verifica um manifesto assinado, a versão e o hash SHA-256 do download. Uma atualização que falhar em alguma verificação não será instalada. Os detalhes estão em [publicação de atualizações](../../docs/releasing-updates.md).

[Aplicativo para Windows](../../clients/windows-app/README.md) · [Clientes em Rust](../../clients/README.md) · [Cérebro em Python](../../src/heffy/) · [Protocolo](../../protocol/)

</details>

## Compilar a partir do código-fonte

No Windows x64, instale o Python 3.13, o Rust com a toolchain MSVC, o Visual Studio C++ Build Tools e o Windows SDK. Use uma pasta com um caminho curto e execute:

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

[Gerar o MSI](../../clients/windows/README.md) explica como criar o instalador. Para enviar uma correção ou uma ideia, comece por [CONTRIBUTING.md](../../CONTRIBUTING.md).

## Quer ajudar o Heffy a crescer?

**O Heffy é gratuito e de código aberto, e queremos que continue assim.** Se a sua empresa quiser apoiar o projeto, criar algo com ele ou precisar de uma versão para a própria equipe, será um prazer conversar.

<p align="center">
  <a href="https://go.cloudroom.dev/ua5012bd06" rel="sponsored noopener"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/cloudroom-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/cloudroom.webp" width="99%" alt="Feito com o Cloudroom: os agentes que escrevem o código do Heffy rodam no Cloudroom, com agentes em nuvem de código aberto, qualquer modelo, qualquer ambiente de execução e qualquer assinatura. Experimente o Cloudroom."></picture></a>
</p>

<p align="center">
  <a href="mailto:nikpopovai@proton.me"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/your-logo-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/your-logo.webp" width="99%" alt="Seu logotipo aqui: este espaço está disponível. Apoie o projeto e o seu logotipo entra bem aqui na página. Fale com a gente."></picture></a>
</p>

### Também do criador do Heffy

<p align="center">
  <a href="https://nikpopov.com"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/nik-popov-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/nik-popov.webp" width="49%" alt="Criado por Nik Popov (@nikpopov.ai), criador do Heffy e de outras ferramentas de IA. Acesse nikpopov.com."></picture></a>
  <a href="https://www.skool.com/gridme-ai-animation-2d-3d-2127"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/gridme-club-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/gridme-club.webp" width="49%" alt="GridMe no Skool: vídeos animados com IA e mais de 90 estilos prontos para Claude, ChatGPT e Gemini. Grátis por 7 dias, depois $39 por mês. Entre no GridMe."></picture></a>
</p>

### Novidade do criador

<p align="center">
  <a href="https://nikpopov.com/editing"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/gridme-edit.webp" width="270"><img src="../../docs/assets/readme/partners/gridme-edit.webp" width="32.5%" alt="GridMe Edit, $87: você grava a si mesmo e o seu agente de IA edita o vídeo. Adquira o GridMe Edit."></picture></a>
  <a href="https://nikpopov.com/ai-double"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/ai-double.webp" width="270"><img src="../../docs/assets/readme/partners/ai-double.webp" width="32.5%" alt="Seu dublê de IA, $67: você se grava uma vez e, depois disso, o seu dublê fala tudo o que você escrever. Veja o dublê de IA."></picture></a>
  <a href="https://dmtrigger.app"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/dm-trigger.webp" width="270"><img src="../../docs/assets/readme/partners/dm-trigger.webp" width="32.5%" alt="DM Trigger, grátis: uma alternativa de código aberto ao ManyChat para Instagram que roda no seu próprio servidor. Abra o DM Trigger."></picture></a>
</p>

<p align="center">
  <a href="https://nikpopov.com/3d"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/gridme-3d-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/gridme-3d.webp" width="49%" alt="GridMe 3D, $147: ensine seu agente de IA a criar vídeos em 3D no Blender. Adquira o GridMe 3D."></picture></a>
  <a href="https://nikpopov.com/content-factory"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/content-factory-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/content-factory.webp" width="49%" alt="Content Factory, $297: encontra ideias, escreve roteiros, faz Reels e os publica. Veja o Content Factory."></picture></a>
</p>

<p align="center">
  <picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/waitlist-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/waitlist.webp" width="99%" alt="Um curso de vibe coding está a caminho e chega em breve. Ao entrar na lista de espera, você ganha de presente um pacote de habilidades de segurança."></picture>
</p>

**Vamos construir algo juntos.** Se o seu aplicativo ou serviço é algo que o Heffy deveria saber usar, podemos fazer os dois trabalharem juntos.

**Uma versão para a sua equipe.** Quando a sua equipe usa aplicativos e regras próprios, podemos configurar o Heffy para se ajustar a eles.

Para patrocínios, parcerias e projetos sob medida: [nikpopovai@proton.me](mailto:nikpopovai@proton.me)

Se o Heffy é útil para você, também dá para [patrocinar o projeto no GitHub](https://github.com/sponsors/arcticloud).

Obrigado a [Walid Boulanouar](https://github.com/walidboulanouar) e aos colaboradores que criaram o projeto original.

## Licença

[MIT](../../LICENSE) · [Avisos de terceiros](../../clients/windows/packaging/THIRD-PARTY-NOTICES.txt)
