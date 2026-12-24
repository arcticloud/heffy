<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/title-phone.webp">
    <img src="../../docs/assets/readme/title.webp" width="100%" alt="Heffy. Вы говорите, а он кликает. Бесплатный голосовой агент для Windows.">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/hero-phone.webp">
    <img src="../../docs/assets/readme/hero.webp" width="100%" alt="В ролике вы говорите: «Хеффи, найди счета за прошлый месяц и отправь их Анне на почту». Heffy выбирает три файла, прикрепляет их к новому письму и перед отправкой спрашивает: «Отправить письмо Анне?»">
  </picture>
</p>

<p align="center">
  <a href="https://github.com/arcticloud/heffy/releases/latest/download/Heffy-windows-x64.msi"><img src="../../docs/assets/readme/btn-get.webp" height="52" alt="Скачать для Windows"></a>
  <a href="#что-он-умеет"><img src="../../docs/assets/readme/btn-what.webp" height="52" alt="Что он умеет?"></a>
  <a href="#это-безопасно"><img src="../../docs/assets/readme/btn-safe.webp" height="52" alt="Это безопасно?"></a>
</p>

<p align="center">
  <strong>Вы говорите или пишете, что нужно сделать, а Heffy кликает и печатает за вас в приложениях Windows.</strong><br>
  Это ранняя версия, и мы делаем её у всех на виду. Если Heffy где-то застрянет, напишите нам, пожалуйста, в <a href="https://github.com/arcticloud/heffy/issues">Issues</a>.
</p>

[English](../../README.md) · **Русский** · [Español](README.es.md) · [Português (Brasil)](README.pt-BR.md) · [Deutsch](README.de.md) · [Français](README.fr.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [हिन्दी](README.hi.md) · [العربية](README.ar.md)

> Это перевод английского README. Если они расходятся, верен английский.

## Что он умеет?

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/bento1-phone.webp">
    <img src="../../docs/assets/readme/bento1.webp" width="100%" alt="Назовите его имя один раз и продолжайте говорить: «Хеффи, открой Edge», затем «новая вкладка», затем «открой Pinterest». Приложения и сайты он открывает по названию, например когда вы говорите «Хеффи, открой браузер». Ещё он нажимает кнопку, которую вы назовёте, например «Экспорт в PDF» в окне сохранения.">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/bento2-phone.webp">
    <img src="../../docs/assets/readme/bento2.webp" width="100%" alt="В фоновом режиме Heffy добавляет диаграмму в Excel, пока вы продолжаете печатать в Word. Он следует за вами на второй монитор. Быстрые команды вроде «прокрути вниз» работают на 11 языках и выполняются на вашем компьютере без модели.">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/bento3-phone.webp">
    <img src="../../docs/assets/readme/bento3.webp" width="100%" alt="Heffy работает с моделями OpenAI, Claude, Gemini, DeepSeek и OpenRouter либо с Ollama, LM Studio и моделями на вашем компьютере. Вы можете выбрать одного из девяти спутников или обойтись без них.">
  </picture>
</p>

О чём ещё его можно попросить, смотрите в [20 примерах запросов](../../docs/guide/what-heffy-can-do.md).

## Это безопасно?

Обычные вещи Heffy делает сразу: открывает, кликает, прокручивает и печатает. Но если шаг может вам дорого обойтись, он останавливается и сначала спрашивает. Вот такие шаги:

- удаление, отправка или публикация,
- оплата, ввод пароля или данных карты,
- изменение системных настроек или установка программ,
- запуск команды в терминале.

Часто ответить можно вслух. Для оплаты и паролей всегда нужен ваш собственный клик. Остановить Heffy можно в любой момент: **дважды быстро нажмите Esc**.

Heffy может неверно понять то, что видит на экране, поэтому проверьте получателя и вложения, прежде чем подтвердить отправку письма. Полные правила и закрытый способ сообщить об уязвимости описаны в [SECURITY.md](../../SECURITY.md).

## Что уходит с моего компьютера?

<p align="center">
  <picture>
    <source media="(max-width: 767px)" srcset="../../docs/assets/readme/privacy-phone.webp">
    <img src="../../docs/assets/readme/privacy.webp" width="100%" alt="Два списка. На вашем компьютере остаётся то, что Heffy слышит, пока ждёт своего имени, а ещё ваши API-ключи в Диспетчере учётных данных Windows, быстрые команды, настройки и логи. В выбранную вами модель уходят ваш запрос, скриншоты, текст из приложений, названия кнопок, а при облачном распознавании речи и ваш голос.">
  </picture>
</p>

При работе с облачной моделью ваш запрос, скриншоты, текст из приложений и названия кнопок уходят выбранному провайдеру. Если включить память, вместе с ними может передаваться краткая сводка недавних задач. Облачная проверка безопасности, если вы её выберете, тоже получает предлагаемое действие и скриншот. Облачное распознавание речи отправляет ваше аудио в сервис расшифровки.

В режиме **Оставить на этом компьютере** анализ экрана, распознавание речи и планирование идут на вашем компьютере, как только загрузятся модели. Остальные приложения работают как обычно, поэтому отправленное вами письмо всё равно дойдёт до получателя.

Если вы хотите, чтобы Heffy видел только одно окно, выберите **Одно приложение**. В этом режиме он закрашивает чёрным поля для паролей, о которых ему сообщает Windows, хотя некоторые приложения свои поля не помечают. Ваши API-ключи хранятся в Диспетчере учётных данных Windows, а отчёты о сбоях отключены, пока вы сами их не включите. Подробнее об этом читайте в разделе [Безопасность и приватность](../../docs/guide/safety.md).

## Как его установить?

Вам понадобится 64-разрядный компьютер с Windows 10 или 11. Выполните эту команду в PowerShell:

```powershell
irm https://raw.githubusercontent.com/arcticloud/heffy/main/scripts/install.ps1 | iex
```

[Скрипт](../../scripts/install.ps1) скачивает последнюю версию установщика, проверяет её хеш SHA-256 и запускает Windows Installer. Python уже внутри. Можно и самому скачать [Heffy-windows-x64.msi](https://github.com/arcticloud/heffy/releases/latest/download/Heffy-windows-x64.msi).

<details>
<summary>Проверить MSI вручную</summary>

Скачайте [SHA256SUMS](https://github.com/arcticloud/heffy/releases/latest/download/SHA256SUMS) в ту же папку, где лежит MSI, и выполните в ней эту команду. Открывайте MSI, только если проверка выведет `OK`.

```powershell
$f = "Heffy-windows-x64.msi"
$line = @(Select-String -LiteralPath .\SHA256SUMS -SimpleMatch "  $f")
$hash = if (Test-Path -LiteralPath $f) { (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash }
if ($hash -and $line.Count -eq 1 -and $line[0].Line.Split(" ")[0] -eq $hash) { "OK: matches SHA256SUMS" } else { "STOP: does not match, do not run it" }
```

Файл MSI пока не подписан, поэтому SmartScreen может предупредить о неизвестном издателе. Если хеш совпал, нажмите **More info** («Подробнее»), а затем **Run anyway** («Выполнить в любом случае»).

А через GitHub CLI можно узнать, какой рабочий процесс собрал этот файл:

```powershell
gh attestation verify Heffy-windows-x64.msi --repo arcticloud/heffy --signer-workflow arcticloud/heffy/.github/workflows/release.yml
```

</details>

У Heffy также есть отдельное [приложение для macOS](../../app/) и [предварительная версия клиента для Linux](../../clients/README.md#linux-client).

### Попробуйте за минуту

При настройке вы выбираете модель, нажимаете **Сделай за меня** и включаете отклик на имя. После этого попробуйте вот что:

1. Скажите **«Хеффи, открой Блокнот»**. Блокнот откроется, и кликать не придётся.
2. Кликните в пустое окно Блокнота, зажмите **Ctrl+Space**, скажите **«напечатай привет»** и отпустите клавиши. Слово появится.
3. Зажмите те же клавиши и скажите **«отмени последнее действие»**. Слово исчезнет.

Вы также можете напечатать запрос в панели Heffy. [Руководство по началу работы](../../docs/guide/getting-started.md) объясняет всё остальное, а раздел [Решение проблем](../../docs/guide/troubleshooting.md) поможет, если что-то пойдёт не так.

## Как всё устроено

Приложение для Windows написано на Rust и запускает на вашем компьютере процесс Python. Этот процесс планирует каждый шаг с помощью выбранной вами модели и проверяет его, прежде чем приложение кликнет или что-то напечатает. Настроить Heffy можно и из вашего кодового агента, через его [CLI и MCP-сервер](../../skills/heffy/SKILL.md).

<details>
<summary>Как связаны части программы и как проверяются обновления</summary>

```mermaid
flowchart TD
  W[Windows app] --> C[Rust client core]
  C <--> B[Local Python brain]
  C <--> I[Windows capture and input]
  L[Rust CLI clients] <--> B
  B <--> M[Local models]
  B <-->|If selected| P[Cloud model and speech providers]
```

Оба процесса общаются через локальный WebSocket по адресу `/v1/session`. Heffy ищет обновления раз в день, если оставить эту настройку включённой. Перед установкой он проверяет подписанный манифест, версию и хеш SHA-256 скачанного файла. Обновление, которое не прошло проверку, не устанавливается. Подробности читайте на странице [Выпуск обновлений](../../docs/releasing-updates.md).

[Приложение для Windows](../../clients/windows-app/README.md) · [Клиенты на Rust](../../clients/README.md) · [Мозг на Python](../../src/heffy/) · [Протокол](../../protocol/)

</details>

## Сборка из исходного кода

На Windows x64 установите Python 3.13, Rust с набором инструментов MSVC, Visual Studio C++ Build Tools и Windows SDK. Выберите папку с коротким путём и выполните:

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

О сборке установщика читайте в разделе [Сборка MSI](../../clients/windows/README.md). Если хотите прислать исправление или идею, начните с [CONTRIBUTING.md](../../CONTRIBUTING.md).

## Хотите помочь Heffy расти?

**Heffy бесплатен и с открытым исходным кодом, и мы хотим, чтобы так и оставалось.** Если ваша компания хочет поддержать проект, создать что-то на его базе или нуждается в версии для своей команды, будем рады пообщаться.

<p align="center">
  <a href="https://go.cloudroom.dev/ua5012bd06" rel="sponsored noopener"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/cloudroom-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/cloudroom.webp" width="99%" alt="Сделано с Cloudroom: агенты, которые пишут код Heffy, работают в Cloudroom – с облачными агентами с открытым исходным кодом, любой моделью, любой обвязкой и любой подпиской. Попробовать Cloudroom."></picture></a>
</p>

<p align="center">
  <a href="mailto:nikpopovai@proton.me"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/your-logo-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/your-logo.webp" width="99%" alt="Здесь может быть ваш логотип: место свободно. Поддержите проект, и ваш логотип появится прямо здесь на странице. Написать нам."></picture></a>
</p>

### Другие проекты автора Heffy

<p align="center">
  <a href="https://nikpopov.com"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/nik-popov-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/nik-popov.webp" width="49%" alt="Автор – Nik Popov (@nikpopov.ai), создатель Heffy и других ИИ-инструментов. Перейти на nikpopov.com."></picture></a>
  <a href="https://www.skool.com/gridme-ai-animation-2d-3d-2127"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/gridme-club-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/gridme-club.webp" width="49%" alt="GridMe на Skool: анимационные видео с помощью ИИ, 90+ готовых стилей для Claude, ChatGPT и Gemini. 7 дней бесплатно, затем $39 в месяц. Присоединиться к GridMe."></picture></a>
</p>

### Новое от автора

<p align="center">
  <a href="https://nikpopov.com/editing"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/gridme-edit.webp" width="270"><img src="../../docs/assets/readme/partners/gridme-edit.webp" width="32.5%" alt="GridMe Edit, $87: вы снимаете себя на камеру, а ваш ИИ-агент монтирует видео. Получить GridMe Edit."></picture></a>
  <a href="https://nikpopov.com/ai-double"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/ai-double.webp" width="270"><img src="../../docs/assets/readme/partners/ai-double.webp" width="32.5%" alt="Ваш ИИ-двойник, $67: вы снимаете себя один раз, и после этого двойник говорит всё, что вы напишете. Посмотреть ИИ-двойника."></picture></a>
  <a href="https://dmtrigger.app"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/dm-trigger.webp" width="270"><img src="../../docs/assets/readme/partners/dm-trigger.webp" width="32.5%" alt="DM Trigger, бесплатно: альтернатива ManyChat для Instagram с открытым исходным кодом, которая работает на вашем сервере. Открыть DM Trigger."></picture></a>
</p>

<p align="center">
  <a href="https://nikpopov.com/3d"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/gridme-3d-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/gridme-3d.webp" width="49%" alt="GridMe 3D, $147: научите своего ИИ-агента делать 3D-видео в Blender. Получить GridMe 3D."></picture></a>
  <a href="https://nikpopov.com/content-factory"><picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/content-factory-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/content-factory.webp" width="49%" alt="Content Factory, $297: находит идеи, пишет сценарии, делает Reels и публикует их. Посмотреть Content Factory."></picture></a>
</p>

<p align="center">
  <picture><source media="(max-width: 600px)" srcset="../../docs/assets/readme/partners/waitlist-narrow.webp" width="270"><img src="../../docs/assets/readme/partners/waitlist.webp" width="99%" alt="Курс по вайб-кодингу уже в пути, скоро запуск. Запишитесь в лист ожидания и получите в подарок набор скиллов по безопасности."></picture>
</p>

**Сделаем что-нибудь вместе.** Если Heffy стоит уметь работать с вашим приложением или сервисом, мы можем связать их вместе.

**Версия для вашей команды.** Если ваша команда работает со своими приложениями и по своим правилам, мы можем настроить Heffy под них.

По вопросам спонсорства, партнёрства и индивидуальной разработки: [nikpopovai@proton.me](mailto:nikpopovai@proton.me)

Если Heffy приносит вам пользу, вы также можете [поддержать проект на GitHub](https://github.com/sponsors/arcticloud).

Спасибо [Walid Boulanouar](https://github.com/walidboulanouar) и участникам, которые создали исходный проект.

## Лицензия

[MIT](../../LICENSE) · [Уведомления о сторонних компонентах](../../clients/windows/packaging/THIRD-PARTY-NOTICES.txt)
