# Инструкция для Opus в Orca: проверка и сборка Heffy 0.2.4

Ты — проверяющий Opus в Orca. Ветка со всей работой: `arcticloud/heffy-024`, последний HEAD ветки (код и ревью безопасности — на `fcc8e75`; после него только docs-коммиты, поверх интеграции `4e1a758`, версии 0.2.4 и пяти раундов фиксов безопасности).
Рабочая папка владельца: `C:\Users\User\orca\workspaces\heffy\heffy-024`.
Сборки/таргеты — `E:\ft-build\heffy-024\final\` (`CARGO_TARGET_DIR=E:\ft-build\heffy-024\final\target`).
Отчёт положить в `C:\ft-app\REPORT-0.2.4-OPUS-REVIEW.md` с вердиктом `PASS / REVISE / BLOCKER`.

**Ревью безопасности:** Codex `gpt-6.2-sol` провёл 5 раундов (`C:\ft-app\REPORT-0.2.4-security.md`,
разделы «Повторная проверка» … «Пятый раунд»); на `fcc8e75` — **итоговый PASS** по всем пунктам.
Найденные и исправленные в 0.2.4 дефекты (проверь, что фиксы на месте и не ослаблены):
- захват S8/S11c: удержание кадра при любом изменении окна/поколения во время grab, `closing`-состояние
  для закрывающегося окна (`forget` после `DestroyWindow`, `Option<bool>` — живое скрытое окно после
  неудачного `DestroyWindow` остаётся на учёте с отказом WDA до подтверждённого исчезновения);
- голос B2: подтверждение только если `silent`-интервал с реальными метками покрывает весь записанный PCM
  ответа; `CapturedAudio`/`CaptureClock` переводят 100-нс метки WASAPI через `QueryPerformanceFrequency`
  (любая частота QPC), `TIMESTAMP_ERROR`/ненадёжные метки fail-closed; `Verdict.voice_ok`, `tainted`,
  ожидание до 1 с, старые клиенты без покрытия — только клик; опасные `confirm_risky` — только клик;
- установщик: `SetProperty Id` = имя каждого deferred action, 4 нормализатора `0`/`1` для пустых чекбоксов,
  один `After`/`Before` у действий; выбор пишется атомарно `SaveMachineChoice` в
  `HKLM\Software\Heffy\Installer\Users\[UserSID]` = `v1|[STARTWITHWINDOWS]|[ProductCode][Date][Time]|[CHOICECONFIRMED]`
  (SYSTEM, `Impersonate=no`), `CHOICECONFIRMED=1` только по `Next` на OptionsDlg; при `/passive`/`/silent`
  major upgrade `Run` не меняется и запечатанный `launch_at_login` не перезаписывается; потреблённый штамп
  хранится в Credential Manager;
- P2: `open.launch.direct`, проверка приватности существующей `~/.heffy` по ACL.

## Сначала подтяни ветку

```sh
cd C:/Users/User/orca/workspaces/heffy/heffy-024
git status --short
git fetch origin
git checkout arcticloud/heffy-024
git pull --rebase origin arcticloud/heffy-024
```

Если в worktree есть чужие незакоммиченные правки — не затирай, собери в отдельном worktree/клоне:
`git clone --branch arcticloud/heffy-024 https://github.com/arcticloud/heffy.git E:/ft-build/heffy-024/final/wt`.

## Что вошло в 0.2.4 (проверить по существу)

Отчёты по каждой задаче: `C:\ft-app\REPORT-0.2.4-*.md`, UX-решения: `C:\ft-app\UX-RIVALS-DECISIONS.md`,
разбивка: `HANDOFF-0.2.4-TASKS.md`, `HANDOFF-0.2.4-UX-TASKS.md` в репо.

1. **A — `~/.heffy` ACL** (`arcticloud/024-home-acl`): `home_acl.rs`, `home.py`, `_win32.py`, `folder.rs`,
   `trust.rs`, `brainhost.rs`, `ui/app.js`, кнопка `Repair access` (UAC-починка владельца/наследования).
   Проверить: повышенный процесс не создаёт пользовательские папки Heffy; приватный ACL даёт SID пользователя,
   а не только OWNER RIGHTS; починка не ослабляет ACL; `PermissionError` на `control-*.tmp` лечится.
2. **B — голос и честность** (`024-b1-honest`, `024-b2-voice`, `024-b3-frames`, `024-b4-human-test`):
   - B1: в dry-run/guide шаги/итог честные («Would open…», «I only showed what I would do. Nothing was clicked.»),
     безопасные простые действия (`open.launch`, команды без модели) выполняются сразу в любом режиме,
     новый дефолт — `background`; подсказки с кнопкой и голосом «Heffy, делай сразу», не повторяются после «Не надо».
   - B2: голосовое «да/нет» на подтверждение (S17/S20/S22), опасные `confirm_risky` — только клик; детектор
     «Sound was playing» смотрит на уровень звука, а не на открытый поток.
   - B3: «Открой Эдж, Майкрософт» = один Edge без microsoft.com; «Хэффи это тут» в заголовке;
     закрывающееся окно подтверждения не валит `check_capture_windows` (S8/S11c не ослаблены).
   - B4: `tests/test_human_b4.py` — тест «как у человека» (тихо — сразу; звук → вопрос → голосовое «да» → фейковый
     запуск; честный отказ; русская фраза Edge).
3. **C — скриншоты** (`024-shots`): `WDA_EXCLUDEFROMCAPTURE` только на время кадра; иначе `WDA_NONE`;
   S8/S11c (если окно не спрятать — кадр держится) сохранены.
4. **D — модели** (`024-models`): списки моделей у провайдеров, у Codex живой `model/list` + запасной default;
   `Model.recommended`, dropdown с `Other…`; онбординг и Настройки → Модели.
5. **E — установщик** (`024-installer` + фиксы `024-fix-msi`/`024-fix-p2`): страница опций (автозапуск,
   ярлык на рабочем столе, ярлык в Пуске, «Открыть Heffy после установки») по умолчанию вкл.; выбор в
   `HKCU\Software\Heffy\Installer` для страницы/обновления, а доверенный выбор — атомарно в
   `HKLM\Software\Heffy\Installer\Users\[UserSID]` (см. блок безопасности выше); `Run\Heffy` от
   пользователя (deferred/impersonated), при неподтверждённом `/passive` major upgrade не трогается; запуск
   после установки — `WixUnelevatedShellExec` (не от админа); `autostart.rs` синхронизирует выбор;
   `Settings::new_install()` включает `launch_at_login`.
6. **UX** (`024-ux-onboarding`, `024-ux-panel`, `024-ux-pill`, `024-ux-errors`, `024-ux-confirm`, `024-ux-settings`,
   `024-ux-tray`): онбординг 4 шага (`agent/share/voice/ready`, проба голоса, Advanced); панель сама открывается
   на confirm/ошибку, Show me / Do it + More modes; верхняя пилюля статуса + Stop; карточка ошибки
   причина → действие → что работает, `Your request is saved`; подтверждение `Don't send / Allow`, дефолт 12 с,
   `detail` до 15 с (≤60), `Click Allow. Voice can't approve this.` / `Say yes or no, or click.`;
   настройки 5 вкладок (`General`, `Models & keys`, `Voice`, `Companion`, `System`); умный трей (статус,
   fix-first, Answer, Stop, History по наличию).
   **Продуктовый момент из интеграции:** в онбординге после слияния UX-1 с B1 режим `background` уже выбран по
   умолчанию; прежний лок UX-1 «сначала явно выбери режим» ослаблен — проверь, устраивает ли, и отметь в отчёте.
7. **F — alt-handsoff / alt-instant**: `arcticloud/alt-handsoff` (`cb86500`) — 4 High из G2 закрыты + фиксы;
   отчёт `REPORT-0.2.4-handsoff.md`. Ревью дельты alt-instant — `REPORT-0.2.4-instant-review.md`, вердикт REVISE:
   High-регрессия португальского `abre o Chrome` и др. в `instant.py` (ветка alt-instant не входит в 0.2.4,
   если ведущий не решит иначе).

## Обязательная проверка безопасности (не ослаблять!)

- **S8/S11c**: защита от захвата экрана; окно не спрятать → кадр держится (`HELD`); `WDA_EXCLUDEFROMCAPTURE`
  только на время кадра; не появилось утечки кадров с настройками/подтверждением.
- **S14a/S14b**: подтверждение только настоящей мышью, пауза, дочитывание длинного текста, «нет ответа = нет»;
  голосовое «да» (B2) не обходит опасные (`confirm_risky`: пароль, оплата, отправка, удаление) и не принимается
  одновременно со звуком из динамиков.
- **S17/S20/S22**: wake-вопрос, голосовое «да» привязано к вопросу и времени, cooldown.
- **Sealed settings / egress / SHA-256 пины**: проверить, что `seal.rs`, `safety/acting.py`, дефолты `mode: background`
  и `launch_at_login: true` не ослабляют запечатанную копию и не меняют egress-хосты; новые файлы моделей
  закреплены по SHA-256.
- **Секреты**: ключи только в Windows Credential Manager; не читать `%LOCALAPPDATA%\Heffy`, `%APPDATA%\Heffy`,
  `~/.codex`, `~/.pi`, `~/.claude`, `.env`; в UI/логах/списках моделей нет ключей.
- **Протокол**: новые поля (`voice`, `saved`, `ConfirmView.*`, `CantThink.*`, `Model.*` и др.) обратно совместимы,
  Python/Rust/Swift/`protocol/heffy-protocol.v1.json` синхронны.
- **Установщик/ACL**: `Run\Heffy` пишется/удаляется от пользователя (не SYSTEM/админа), экранирование кавычек
  в `WriteRunValue` проверить в собранном MSI; `WixUnelevatedShellExec` реально не повышает права; upgrade
  не затирает выбор опций; приложение после установки создаёт `~/.heffy` с владельцем-пользователем.
- **Права/доступ**: ACL `~/.heffy` не становится шире, чем нужно; `HOME`/`APPDATA` не открываются агенту
  (`datadir.rs` `REFUSED` не сломан).

## Что проверить и прогнать

1. `git log --oneline 20462cb..HEAD` — просмотреть изменения и отчёты; искать забытые куски/конфликты слияния.
2. `node --check clients/windows-app/ui/app.js`.
3. Python (Windows, `PYTHONUTF8=1`): целевые тесты `tests/test_human_b4.py`, `test_wake*.py`, `test_open_launch.py`,
   `test_home_folder.py`, `test_connect*.py`, `test_firstrun.py`, `test_windows_msi_installer.py`, `test_brand*.py`;
   затем полный `pytest` (учесть Linux-only падения `test_install_ps1.py` / `python -I` — на Windows должны пройти).
4. Rust на машине владельца (`CARGO_TARGET_DIR=E:\ft-build\heffy-024\final\target`):
   `cargo test -j2 --locked --no-fail-fast` в `clients/`; отдельно `-p heffy-app`, `-p heffy-windows`,
   `-p heffy-client-core`, `-p heffy-protocol`.
   Известные пре-существующие падения на этой машине (воспроизводятся на базе `20462cb`/`1f5c944`):
   `update::install_tests::finish_verifies_while_holding_then_runs_msiexec_and_opens_heffy_again` (ACL/TEMP),
   `history::tests::saves_are_debounced_and_items_bounded` (тайминг под нагрузкой),
   `win::secure::tests::a_whole_screen_scan_stays_in_budget` (системное окно, тайминг). Новые падения — блокер.
5. Сборка MSI: версия в `clients/Cargo.toml`, `pyproject.toml`, `src/heffy/__init__.py` уже `0.2.4`
   (`clients/Cargo.lock` обновлён). Собирает ведущий/пользователь с .NET SDK:
   `powershell -File clients\windows\packaging\build-msi.ps1 -Version 0.2.4`
   (на машине владельца .NET SDK нет — проверь, что скрипт и `Heffy.wxs` валидны, при возможности тестовая сборка
   WiX без установки). MSI не устанавливать в `C:\Program Files\Heffy` без разрешения владельца.
   После сборки: `check-msi.ps1` (проверяет self-test, ярлык на рабочем столе, `Run\Heffy`, сохранённые опции).
6. Живые проверки (если владелец разрешит; иначе отметить «не проверено»): Win+Shift+S/OBS видят окна Heffy;
   запуск после установки не от админа; голосовое «да/нет» с микрофона; реальные скриншоты панели/пилюли.

## Что уже проверено агентами (на 18.12.2026)

- Python в облаке на финальной голове: 724 теста безопасности/целевых + ранее 1500+ (полный прогон на Linux
  блокируют `test_install_ps1.py`/`python -I`-особенности и 3 падения `test_brand_texts.py`, проходящие на Windows).
- Python на Windows владельца: 203 целевых (ACL, branding, wake/B4, open.launch, MSI source, протокол) — passed.
- Rust на Windows владельца: 591 тест в раунде 5 (и 822 в раунде 3): `heffy-protocol`/`heffy-client-core`,
  `heffy-windows`, `heffy-app` — passed, кроме известных пре-существующих флейков ниже.
- Реальная сборка MSI, `/passive` upgrade/uninstall, живой WGC/микрофон/динамики, UAC-починка ACL, WebView2/GUI,
  Credential Manager и старый клиент 0.2.3 на живом профиле **не проверялись** — это задача Opus/владельца.
- `REPORT-0.2.4-fix-cap.md`, `-fix-voice.md`, `-fix-msi.md`, `-fix-p2.md`, `-security.md` — подробности фиксов.

## Критерий приёмки

- Нет новых падений тестов и регрессий; безопасность не ослаблена (см. чек-лист).
- Все ключевые пункты хендофа 0.2.3 закрыты; отчёты на месте.
- В отчёте `C:\ft-app\REPORT-0.2.4-OPUS-REVIEW.md`: вердикт, список найденных проблем (P0/P1/P2),
  что исправлено тобой (если правил), результаты команд, что не проверено и почему.
