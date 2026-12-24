<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/title-phone.webp">
    <img src="../../docs/assets/readme/title.webp" width="100%" alt="Heffy. Sag es, und Heffy klickt. Ein kostenloser Sprachagent für Windows.">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/hero-phone.webp">
    <img src="../../docs/assets/readme/hero.webp" width="100%" alt="In einer animierten Demo sagst du „Heffy, finde die Rechnungen vom letzten Monat und schick sie per E-Mail an Anna“. Heffy wählt drei Dateien aus, hängt sie an eine neue E-Mail an und fragt vor dem Absenden „E-Mail an Anna senden?“.">
  </picture>
</p>

<p align="center">
  <a href="https://github.com/arcticloud/heffy/releases/latest/download/Heffy-windows-x64.msi"><img src="../../docs/assets/readme/btn-get.webp" height="52" alt="Für Windows herunterladen"></a>
  <a href="#was-kann-heffy"><img src="../../docs/assets/readme/btn-what.webp" height="52" alt="Was kann Heffy?"></a>
  <a href="#ist-heffy-sicher"><img src="../../docs/assets/readme/btn-safe.webp" height="52" alt="Ist Heffy sicher?"></a>
</p>

<p align="center">
  <strong>Du sagst oder tippst, was du willst, und Heffy klickt und tippt für dich in deinen Windows-Apps.</strong><br>
  Heffy ist eine frühe Version, die wir öffentlich entwickeln. Wenn Heffy hängen bleibt, sag uns bitte unter <a href="https://github.com/arcticloud/heffy/issues">Issues</a> Bescheid.
</p>

[English](../../README.md) · [Русский](README.ru.md) · [Español](README.es.md) · [Português (Brasil)](README.pt-BR.md) · **Deutsch** · [Français](README.fr.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [हिन्दी](README.hi.md) · [العربية](README.ar.md)

> Dies ist eine Übersetzung der englischen README. Wenn sich die beiden unterscheiden, gilt die englische Fassung.

## Was kann Heffy?

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/bento1-phone.webp">
    <img src="../../docs/assets/readme/bento1.webp" width="100%" alt="Sag den Namen einmal und sprich weiter: „Heffy, öffne Edge“, dann „neuer Tab“, dann „öffne Pinterest“. Apps und Websites öffnet Heffy, wenn du ihren Namen sagst, zum Beispiel mit „Heffy, öffne den Browser“. Wenn du einen Button nennst, klickt Heffy darauf, zum Beispiel auf „Als PDF exportieren“ in einem Speichern-Dialog.">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/bento2-phone.webp">
    <img src="../../docs/assets/readme/bento2.webp" width="100%" alt="Im Hintergrundmodus fügt Heffy ein Diagramm in Excel ein, während du in Word weitertippst. Heffy folgt dir auf den zweiten Monitor. Schnellbefehle wie „scroll nach unten“ funktionieren in 11 Sprachen und laufen ohne Modell auf deinem PC.">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/bento3-phone.webp">
    <img src="../../docs/assets/readme/bento3.webp" width="100%" alt="Heffy arbeitet mit Modellen von OpenAI, Claude, Gemini, DeepSeek und OpenRouter oder mit Ollama, LM Studio und Modellen auf deinem eigenen PC. Du wählst einen von neun Begleitern oder keinen.">
  </picture>
</p>

Was du Heffy sonst noch auftragen kannst, findest du in den [20 Beispielanfragen](../../docs/guide/what-heffy-can-do.md).

## Ist Heffy sicher?

Alltägliche Dinge wie Öffnen, Klicken, Scrollen und Tippen erledigt Heffy sofort. Wenn bei einem Schritt etwas auf dem Spiel steht, hält Heffy an und fragt dich zuerst:

- beim Löschen, Senden oder Veröffentlichen,
- beim Bezahlen oder beim Eingeben von Passwörtern oder Kartendaten,
- beim Ändern von Systemeinstellungen oder Installieren von Software,
- beim Ausführen eines Terminalbefehls.

Oft kannst du laut antworten. Bei Zahlungen und Passwörtern musst du immer selbst klicken. Du kannst jederzeit **zweimal schnell auf Esc drücken, um Heffy zu stoppen**.

Heffy kann etwas auf dem Bildschirm falsch lesen. Prüfe also Empfänger und Anhänge, bevor du eine E-Mail bestätigst. Die vollständigen Regeln findest du in [SECURITY.md](../../SECURITY.md). Dort steht auch, wie du ein Problem vertraulich meldest.

## Was verlässt meinen PC?

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/privacy-phone.webp">
    <img src="../../docs/assets/readme/privacy.webp" width="100%" alt="Zwei Listen. Auf deinem PC bleiben die Erkennung des Namens, deine API-Schlüssel in der Windows-Anmeldeinformationsverwaltung, Schnellbefehle, Einstellungen und Protokolle. An das von dir gewählte Modell gehen deine Anfrage, Screenshots, Text in Apps, Button-Namen und bei Cloud-Spracherkennung deine Stimme.">
  </picture>
</p>

Bei einem Cloud-Modell gehen deine Anfrage, Screenshots, Text aus Apps und Button-Namen an den Anbieter, den du gewählt hast. Wenn du das Gedächtnis einschaltest, kann auch eine Zusammenfassung der letzten Aufgaben mitgesendet werden. Wenn du eine Sicherheitsprüfung in der Cloud auswählst, erhält auch sie die vorgeschlagene Aktion und einen Screenshot. Bei Cloud-Spracherkennung wird deine Audioaufnahme an den Transkriptionsdienst gesendet.

Mit **Keep it on this PC** (Auf diesem PC behalten) bleiben Bildschirmanalyse, Spracherkennung und Planung auf deinem Computer, sobald die Modelle heruntergeladen sind. Deine anderen Apps arbeiten wie gewohnt weiter. Eine gesendete E-Mail erreicht also trotzdem ihren Empfänger.

Wenn Heffy nur ein einzelnes Fenster sehen soll, wähle **Private mode: one app** (Privatmodus: eine App). Heffy schwärzt die Passwortfelder, die Windows als solche meldet. Manche Apps markieren ihre Felder allerdings nicht. Deine API-Schlüssel bleiben in der Windows-Anmeldeinformationsverwaltung, und Absturzberichte sind ausgeschaltet, bis du sie einschaltest. Weitere Details stehen unter [Sicherheit und Datenschutz](../../docs/guide/safety.md).

## Wie installiere ich Heffy?

Du brauchst Windows 10 oder 11 auf einem 64-Bit-PC. Führe diese Zeile in PowerShell aus:

```powershell
irm https://raw.githubusercontent.com/arcticloud/heffy/main/scripts/install.ps1 | iex
```

Das [Skript](../../scripts/install.ps1) lädt das neueste Installationsprogramm herunter, prüft dessen SHA-256-Hash und startet dann den Windows Installer. Python ist bereits enthalten. Du kannst [Heffy-windows-x64.msi](https://github.com/arcticloud/heffy/releases/latest/download/Heffy-windows-x64.msi) auch selbst herunterladen.

<details>
<summary>Die MSI-Datei von Hand prüfen</summary>

Lade [SHA256SUMS](https://github.com/arcticloud/heffy/releases/latest/download/SHA256SUMS) in denselben Ordner wie die MSI-Datei herunter und führe dort diesen Befehl aus. Öffne die MSI-Datei nur, wenn die Prüfung `OK` ausgibt.

```powershell
$f = "Heffy-windows-x64.msi"
$line = @(Select-String -LiteralPath .\SHA256SUMS -SimpleMatch "  $f")
$hash = if (Test-Path -LiteralPath $f) { (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash }
if ($hash -and $line.Count -eq 1 -and $line[0].Line.Split(" ")[0] -eq $hash) { "OK: matches SHA256SUMS" } else { "STOP: does not match, do not run it" }
```

Die MSI-Datei ist noch nicht signiert. Deshalb warnt SmartScreen möglicherweise vor einem unbekannten Herausgeber. Wenn der Hash übereinstimmt, wähle **More info** („Weitere Informationen“) und dann **Run anyway** („Trotzdem ausführen“).

Du kannst auch mit der GitHub CLI abfragen, welcher Workflow die Datei erstellt hat:

```powershell
gh attestation verify Heffy-windows-x64.msi --repo arcticloud/heffy --signer-workflow arcticloud/heffy/.github/workflows/release.yml
```

</details>

Für Heffy gibt es außerdem eine eigene [macOS-App](../../app/) und eine [Vorschau für den Linux-Client](../../clients/README.md#linux-client).

### In einer Minute ausprobieren

Bei der Einrichtung suchst du dir ein Modell aus, wählst **Do it for me** (Für mich erledigen) und schaltest ein, dass Heffy auf seinen Namen hört. Probiere dann Folgendes aus:

1. Sag **„Heffy, öffne den Editor“**. Der Editor öffnet sich, ohne dass du klickst.
2. Klicke in das leere Dokument, halte **Strg+Leertaste** gedrückt, sag **„tippe hallo“** und lass los. Das Wort erscheint.
3. Halte dieselben Tasten gedrückt und sag **„rückgängig“**. Das Wort ist wieder weg.

Du kannst eine Anfrage auch in Heffys Panel eintippen. Alles Weitere erklärt die [Einstiegsanleitung](../../docs/guide/getting-started.md), und die [Fehlerbehebung](../../docs/guide/troubleshooting.md) hilft, wenn etwas schiefgeht.

## Unter der Haube

Die Windows-App ist in Rust geschrieben und startet einen Python-Prozess auf deinem PC. Dieser Prozess plant jeden Schritt mit dem von dir gewählten Modell und prüft ihn, bevor die App klickt oder tippt. Du kannst Heffy auch aus deinem Coding-Agenten heraus über die [CLI und den MCP-Server](../../skills/heffy/SKILL.md) einrichten.

<details>
<summary>Wie die Teile zusammenhängen und wie Updates geprüft werden</summary>

```mermaid
flowchart TD
  W[Windows app] --> C[Rust client core]
  C <--> B[Local Python brain]
  C <--> I[Windows capture and input]
  L[Rust CLI clients] <--> B
  B <--> M[Local models]
  B <-->|If selected| P[Cloud model and speech providers]
```

Die beiden Prozesse kommunizieren über einen lokalen WebSocket unter `/v1/session`. Heffy sucht einmal am Tag nach Updates, wenn du das eingeschaltet lässt. Bevor ein Update installiert wird, prüft Heffy ein signiertes Manifest, die Version und den SHA-256-Hash des Downloads. Schlägt eine Prüfung fehl, wird das Update nicht installiert. Die Details stehen unter [Updates veröffentlichen](../../docs/releasing-updates.md).

[Windows-App](../../clients/windows-app/README.md) · [Rust-Clients](../../clients/README.md) · [Python-Kern](../../src/heffy/) · [Protokoll](../../protocol/)

</details>

## Aus dem Quellcode bauen

Installiere unter Windows x64 Python 3.13, Rust mit der MSVC-Toolchain, die Visual Studio C++ Build Tools und das Windows SDK. Verwende einen Ordner mit kurzem Pfad und führe Folgendes aus:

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

[MSI bauen](../../clients/windows/README.md) erklärt das Installationsprogramm. Wenn du einen Fix oder eine Idee einreichen möchtest, beginne mit [CONTRIBUTING.md](../../CONTRIBUTING.md).

## Möchtest du Heffy beim Wachsen helfen?

**Heffy ist kostenlos und Open Source, und das soll auch so bleiben.** Wenn dein Unternehmen das Projekt unterstützen oder etwas damit aufbauen möchte oder eine Version für das eigene Team braucht, sprechen wir gerne darüber.

<p align="center">
  <a href="https://go.cloudroom.dev/ua5012bd06" rel="sponsored noopener"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/cloudroom-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/cloudroom.webp" width="99%" alt="Entwickelt mit Cloudroom: Die Agenten, die den Code von Heffy schreiben, laufen in Cloudroom – mit Open-Source-Cloud-Agenten, jedem Modell, jeder Agenten-Umgebung und jedem Abo. Cloudroom ausprobieren."></picture></a>
</p>

<p align="center">
  <a href="mailto:nikpopovai@proton.me"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/your-logo-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/your-logo.webp" width="99%" alt="Dein Logo hier: Dieser Platz ist noch frei. Unterstütze das Projekt, und dein Logo erscheint genau hier auf der Seite. Schreib uns."></picture></a>
</p>

### Mehr vom Entwickler von Heffy

<p align="center">
  <a href="https://nikpopov.com"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/nik-popov-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/nik-popov.webp" width="49%" alt="Entwickelt von Nik Popov (@nikpopov.ai), der Heffy und weitere KI-Tools baut. Besuche nikpopov.com."></picture></a>
  <a href="https://www.skool.com/gridme-ai-animation-2d-3d-2127"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/gridme-club-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/gridme-club.webp" width="49%" alt="GridMe auf Skool: Animierte Videos mit KI und über 90 fertigen Stilen für Claude, ChatGPT und Gemini. 7 Tage kostenlos, danach $39 pro Monat. GridMe beitreten."></picture></a>
</p>

### Neu vom Entwickler

<p align="center">
  <a href="https://nikpopov.com/editing"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/gridme-edit.webp" width="270"><img src="../../docs/assets/readme/partners/gridme-edit.webp" width="32.5%" alt="GridMe Edit, $87: Du filmst dich selbst, und dein KI-Agent schneidet das Video. GridMe Edit holen."></picture></a>
  <a href="https://nikpopov.com/ai-double"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/ai-double.webp" width="270"><img src="../../docs/assets/readme/partners/ai-double.webp" width="32.5%" alt="Dein KI-Double, $67: Du filmst dich einmal, und danach sagt dein Double alles, was du schreibst. KI-Double ansehen."></picture></a>
  <a href="https://dmtrigger.app"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/dm-trigger.webp" width="270"><img src="../../docs/assets/readme/partners/dm-trigger.webp" width="32.5%" alt="DM Trigger, kostenlos: Eine Open-Source-Alternative zu ManyChat für Instagram, die auf deinem eigenen Server läuft. DM Trigger öffnen."></picture></a>
</p>

<p align="center">
  <a href="https://nikpopov.com/3d"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/gridme-3d-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/gridme-3d.webp" width="49%" alt="GridMe 3D, $147: Bring deinem KI-Agenten bei, 3D-Videos in Blender zu erstellen. GridMe 3D holen."></picture></a>
  <a href="https://nikpopov.com/content-factory"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/content-factory-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/content-factory.webp" width="49%" alt="Content Factory, $297: Findet Ideen, schreibt Skripte, erstellt Reels und veröffentlicht sie. Content Factory ansehen."></picture></a>
</p>

<p align="center">
  <picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/waitlist-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/waitlist.webp" width="99%" alt="Ein Vibe-Coding-Kurs ist in Arbeit und kommt bald. Wenn du dich auf die Warteliste setzt, bekommst du ein Sicherheits-Skill-Paket als Geschenk."></picture>
</p>

**Gemeinsam etwas aufbauen.** Wenn Heffy deine App oder deinen Dienst bedienen können soll, können wir beides zusammenbringen.

**Eine Version für dein Team.** Wenn dein Team mit eigenen Apps und Regeln arbeitet, können wir Heffy genau darauf einrichten.

Für Sponsoring, Partnerschaften und individuelle Anpassungen: [nikpopovai@proton.me](mailto:nikpopovai@proton.me)

Wenn dir Heffy weiterhilft, kannst du das Projekt auch [auf GitHub sponsern](https://github.com/sponsors/arcticloud).

Danke an [Walid Boulanouar](https://github.com/walidboulanouar) und die Mitwirkenden, die das ursprüngliche Projekt entwickelt haben.

## Lizenz

[MIT](../../LICENSE) · [Hinweise zu Drittanbietern](../../clients/windows/packaging/THIRD-PARTY-NOTICES.txt)
