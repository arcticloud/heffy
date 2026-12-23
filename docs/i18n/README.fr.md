<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/title-phone.webp">
    <img src="../../docs/assets/readme/title.webp" width="100%" alt="Heffy. Dites-le, il clique. Un agent vocal gratuit pour Windows.">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/hero-phone.webp">
    <img src="../../docs/assets/readme/hero.webp" width="100%" alt="Dans une démo animée, vous dites « Heffy, trouve les factures du mois dernier et envoie-les par e-mail à Anna ». Heffy sélectionne trois fichiers, les joint à un nouvel e-mail et demande « Envoyer l'e-mail à Anna ? » avant de l'envoyer.">
  </picture>
</p>

<p align="center">
  <a href="https://github.com/arcticloud/heffy/releases/latest/download/Heffy-windows-x64.msi"><img src="../../docs/assets/readme/btn-get.webp" height="52" alt="Télécharger pour Windows"></a>
  <a href="#que-peut-il-faire-"><img src="../../docs/assets/readme/btn-what.webp" height="52" alt="Que peut-il faire ?"></a>
  <a href="#est-ce-sûr-"><img src="../../docs/assets/readme/btn-safe.webp" height="52" alt="Est-ce sûr ?"></a>
</p>

<p align="center">
  <strong>Dites ce que vous voulez, ou écrivez-le, et Heffy clique et tape à votre place dans vos applications Windows.</strong><br>
  Heffy en est encore à ses débuts et nous le développons en public. S'il bloque, dites-le-nous dans les <a href="https://github.com/arcticloud/heffy/issues">Issues</a>.
</p>

[English](../../README.md) · [Русский](README.ru.md) · [Español](README.es.md) · [Português (Brasil)](README.pt-BR.md) · [Deutsch](README.de.md) · **Français** · [简体中文](README.zh-CN.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [हिन्दी](README.hi.md) · [العربية](README.ar.md)

> Ceci est une traduction du README anglais. En cas de différence, c'est la version anglaise qui fait foi.

## Que peut-il faire ?

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/bento1-phone.webp">
    <img src="../../docs/assets/readme/bento1.webp" width="100%" alt="Dites son nom une fois et continuez à parler : « Heffy, ouvre Edge », puis « nouvel onglet », puis « ouvre Pinterest ». Il ouvre des applications et des sites par leur nom, par exemple quand vous dites « Heffy, ouvre le navigateur ». Il appuie sur le bouton que vous nommez, par exemple « Exporter en PDF » dans une fenêtre d'enregistrement.">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/bento2-phone.webp">
    <img src="../../docs/assets/readme/bento2.webp" width="100%" alt="En mode arrière-plan, Heffy ajoute un graphique dans Excel pendant que vous continuez à taper dans Word. Il vous suit sur le deuxième écran. Les commandes rapides comme « descends » fonctionnent dans 11 langues et s'exécutent sur votre PC sans modèle.">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/bento3-phone.webp">
    <img src="../../docs/assets/readme/bento3.webp" width="100%" alt="Heffy fonctionne avec les modèles d'OpenAI, Claude, Gemini, DeepSeek et OpenRouter, ou avec Ollama, LM Studio et des modèles sur votre propre PC. Vous choisissez l'un des neuf compagnons, ou aucun.">
  </picture>
</p>

Vous trouverez d'autres idées dans [20 exemples de demandes](../../docs/guide/what-heffy-can-do.md).

## Est-ce sûr ?

Heffy fait tout de suite les actions courantes : ouvrir, cliquer, faire défiler et taper. Il s'arrête pour vous demander votre accord quand une étape peut avoir des conséquences :

- supprimer, envoyer ou publier,
- payer, ou saisir un mot de passe ou des informations de carte bancaire,
- modifier des paramètres système ou installer un logiciel,
- lancer une commande dans le terminal.

Vous pouvez souvent répondre à voix haute. Pour les paiements et les mots de passe, vous devez toujours cliquer vous-même. **Appuyez deux fois rapidement sur Échap pour arrêter Heffy** à tout moment.

Heffy peut mal lire un écran : vérifiez donc le destinataire et les pièces jointes avant de confirmer l'envoi d'un e-mail. Les règles complètes et la marche à suivre pour signaler un problème en privé se trouvent dans [SECURITY.md](../../SECURITY.md).

## Qu'est-ce qui quitte mon PC ?

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/privacy-phone.webp">
    <img src="../../docs/assets/readme/privacy.webp" width="100%" alt="Deux listes. Restent sur votre PC : l'écoute de son nom, vos clés API dans le Gestionnaire d'identification Windows, les commandes rapides, les paramètres et les journaux. Partent vers le modèle que vous avez choisi : votre demande, des captures d'écran, le texte dans les applications, les noms des boutons et, avec la reconnaissance vocale dans le cloud, votre voix.">
  </picture>
</p>

Avec un modèle dans le cloud, votre demande, des captures d'écran, le texte des applications et les noms des boutons sont envoyés au fournisseur que vous avez choisi. Si vous activez la mémoire, un résumé des tâches récentes peut être joint. Si vous choisissez un vérificateur de sécurité dans le cloud, il reçoit aussi l'action proposée et une capture d'écran. La reconnaissance vocale dans le cloud envoie l'audio au service de transcription.

Avec **Keep it on this PC** (tout garder sur ce PC), l'analyse d'écran, la reconnaissance vocale et la planification restent sur votre ordinateur une fois les modèles téléchargés. Vos autres applications fonctionnent toujours comme d'habitude : un e-mail que vous envoyez arrive donc bien à son destinataire.

Si vous voulez que Heffy ne voie qu'une seule fenêtre, choisissez **Private mode: one app** (mode privé : une seule application). Il masque en noir les champs de mot de passe que Windows lui signale, même si certaines applications ne signalent pas les leurs. Vos clés API restent dans le Gestionnaire d'identification Windows, et les rapports de plantage sont désactivés tant que vous ne les activez pas. Vous trouverez plus de détails dans [Sécurité et confidentialité](../../docs/guide/safety.md).

## Comment l'installer ?

Il vous faut Windows 10 ou 11 sur un PC 64 bits. Exécutez cette ligne dans PowerShell :

```powershell
irm https://raw.githubusercontent.com/arcticloud/heffy/main/scripts/install.ps1 | iex
```

Le [script](../../scripts/install.ps1) télécharge le dernier programme d'installation, vérifie son empreinte SHA-256, puis lance Windows Installer. Python est inclus. Vous pouvez aussi télécharger [Heffy-windows-x64.msi](https://github.com/arcticloud/heffy/releases/latest/download/Heffy-windows-x64.msi) vous-même.

<details>
<summary>Vérifier le fichier MSI manuellement</summary>

Téléchargez [SHA256SUMS](https://github.com/arcticloud/heffy/releases/latest/download/SHA256SUMS) dans le même dossier que le MSI et exécutez-y cette commande. N'ouvrez le MSI que si la vérification affiche `OK`.

```powershell
$f = "Heffy-windows-x64.msi"
$line = @(Select-String -LiteralPath .\SHA256SUMS -SimpleMatch "  $f")
$hash = if (Test-Path -LiteralPath $f) { (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash }
if ($hash -and $line.Count -eq 1 -and $line[0].Line.Split(" ")[0] -eq $hash) { "OK: matches SHA256SUMS" } else { "STOP: does not match, do not run it" }
```

Le MSI n'est pas encore signé : SmartScreen peut donc vous avertir que l'éditeur est inconnu. Si l'empreinte correspond, choisissez **More info** (« Informations complémentaires »), puis **Run anyway** (« Exécuter quand même »).

Vous pouvez aussi demander à la CLI GitHub quel workflow a généré le fichier :

```powershell
gh attestation verify Heffy-windows-x64.msi --repo arcticloud/heffy --signer-workflow arcticloud/heffy/.github/workflows/release.yml
```

</details>

Heffy dispose aussi d'une [application macOS](../../app/) distincte et d'une [préversion du client Linux](../../clients/README.md#linux-client).

### Essayez-le en une minute

Lors de la configuration, choisissez un modèle, sélectionnez **Do it for me** (fais-le pour moi) et activez l'écoute du nom. Ensuite, essayez ceci :

1. Dites **« Heffy, ouvre le bloc-notes »**. Le Bloc-notes s'ouvre sans que vous ayez à cliquer.
2. Cliquez dans la note vide, maintenez **Ctrl+Espace**, dites **« tape bonjour »** puis relâchez. Le mot apparaît.
3. Maintenez les mêmes touches et dites **« annule la dernière action »**, et le mot disparaît.

Vous pouvez aussi taper une demande dans le panneau de Heffy. Le [guide de démarrage](../../docs/guide/getting-started.md) couvre le reste, et la page [Dépannage](../../docs/guide/troubleshooting.md) vous aide en cas de problème.

## Sous le capot

L'application Windows est écrite en Rust et lance un processus Python sur votre PC. Ce processus planifie chaque étape avec le modèle que vous avez choisi et la vérifie avant que l'application ne clique ou ne tape. Vous pouvez aussi configurer Heffy depuis votre agent de codage grâce à [sa CLI et son serveur MCP](../../skills/heffy/SKILL.md).

<details>
<summary>Comment les composants communiquent et comment les mises à jour sont vérifiées</summary>

```mermaid
flowchart TD
  W[Windows app] --> C[Rust client core]
  C <--> B[Local Python brain]
  C <--> I[Windows capture and input]
  L[Rust CLI clients] <--> B
  B <--> M[Local models]
  B <-->|If selected| P[Cloud model and speech providers]
```

Les deux processus communiquent via un WebSocket local sur `/v1/session`. Heffy recherche des mises à jour une fois par jour si vous laissez cette option activée. Avant d'en installer une, il vérifie un manifeste signé, la version et l'empreinte SHA-256 du fichier téléchargé. Une mise à jour qui échoue à une vérification n'est pas installée. Les détails se trouvent dans [publication des mises à jour](../../docs/releasing-updates.md).

[Application Windows](../../clients/windows-app/README.md) · [Clients Rust](../../clients/README.md) · [Cerveau Python](../../src/heffy/) · [Protocole](../../protocol/)

</details>

## Compiler depuis les sources

Sur Windows x64, installez Python 3.13, Rust avec la chaîne d'outils MSVC, Visual Studio C++ Build Tools et le SDK Windows. Utilisez un dossier au chemin court et exécutez :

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

[Construire le MSI](../../clients/windows/README.md) explique la création du programme d'installation. Pour proposer un correctif ou une idée, commencez par [CONTRIBUTING.md](../../CONTRIBUTING.md).

## Sponsors et partenaires

Heffy est gratuit. S'il vous est utile, vous pouvez [le sponsoriser sur GitHub](https://github.com/sponsors/arcticloud). Les entreprises qui souhaitent devenir sponsors ou partenaires peuvent écrire à nikpopovai@proton.me.

<a href="https://go.cloudroom.dev/ua5012bd06"><img src="../../docs/assets/readme/cloudroom.png" width="40" height="40" align="left" alt="Logo Cloudroom"></a> **Développé avec [Cloudroom](https://go.cloudroom.dev/ua5012bd06).** Les agents qui écrivent le code de Heffy tournent dans Cloudroom, qui vous donne accès à des agents cloud open source avec le modèle, le harness et l'abonnement de votre choix.
<br clear="left">

Merci à [Walid Boulanouar](https://github.com/walidboulanouar) et aux contributeurs qui ont construit le projet d'origine.

## Licence

[MIT](../../LICENSE) · [Mentions de logiciels tiers](../../clients/windows/packaging/THIRD-PARTY-NOTICES.txt)
