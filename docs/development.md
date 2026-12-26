# Сборка, проверка и сопровождение ChampTKD

[Документация](README.md) · [Проверка команд и импорта](qa-command-scope.md) · [Проверки GitHub](../.github/workflows/ci.yml)

Команды ниже выполняются в PowerShell из корня репозитория. Примеры рассчитаны на Windows x64, MSVC Build Tools с C++ и Windows SDK, Rust stable, Node.js 22, Python 3.12 и Microsoft Edge. Для графического приложения нужен WebView2. Параметры Rust указаны в [rust-toolchain.toml](../rust-toolchain.toml). Версия приложения берётся из [Cargo.toml](../Cargo.toml).

## Как устроен проект

| Каталог | Что искать |
|---|---|
| [champ-core](../crates/champ-core/) | Категории, жеребьёвка, сетки, этапы, места и командный зачёт |
| [champ-bout](../crates/champ-bout/) | Таймер, оценки, нарушения, эмулятор и журнал встречи |
| [champ-mat](../crates/champ-mat/) | Состояние ковра, подготовка боя, источники оценок, восстановление |
| [champ-store](../crates/champ-store/) | SQLite, миграции, резервные копии, ревизии |
| [champ-phone](../crates/champ-phone/) | Локальный сервер, QR, роли и проверка нажатий |
| [champ-rachok](../crates/champ-rachok/README.md) | Работа с внешней панелью |
| [src-tauri](../apps/desktop/src-tauri/src/) | Окна программы, команды, обмен между ноутбуками, отчёты |
| [ui](../apps/desktop/ui/src/) | Интерфейсы ноутбука и телефона, табло, печать и переводы |

### Как добавить или проверить этап

1. В [division.rs](../crates/champ-core/src/division.rs) определены границы и выбор правила для текущего круга. В одной дисциплине допускаются разные границы двух типов. Каждая задаётся числом от 1 до 31. Отсчёт от начала пропускает пустые уровни сетки. При совпадении срабатывает правило от финала.
2. [Редактор](../apps/desktop/ui/src/components/BoutFormatEditor.tsx) один для секретариата и головного ковра. [Правила формы](../apps/desktop/ui/src/components/boutFormat.ts) преобразуют данные для записи. [Секретариат](../apps/desktop/src-tauri/src/secretary.rs) повторно проверяет весь набор перед сохранением. Одна смена кодируется объектом, несколько — массивом.
3. [Подготовка встречи](../crates/champ-mat/src/setup.rs) и расчёт длительности должны одинаково определять формат. Сверяйте после повторного открытия турнира на сетке с пропусками первого круга. Учтите, что перед жеребьёвкой план использует базовые значения.
4. [Обмен между ноутбуками](../apps/desktop/src-tauri/src/lan.rs) учитывает возможности ковра. Проверьте подключение старого клиента, синхронизацию, отказ в переносе без снятия категории, обновление клиента, запуск встречи и возврат результата.

## Подготовка и тестирование

Для проверки уведомлений нужен `cargo-about`. Если нужные версии утилит ещё не установлены, выполните `cargo install cargo-about --version 0.9.3 --locked` и `cargo install cargo-deny --version 0.20.2 --locked`.

После смены ветки или обновления зависимостей установите пакеты из фиксированных списков. Команда `npm ci` пересоздаёт папку зависимостей. Для локальной разработки с Tauri CLI дополнительно выполните `npm.cmd --prefix apps/desktop ci`.

```powershell
npm.cmd --prefix apps/desktop/ui ci
npm.cmd --prefix apps/desktop/ui run build
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --no-fail-fast
node --test "scripts/*.test.mjs"
node scripts/third-party-notices.mjs --check
npm.cmd --prefix apps/desktop/ui run lint
npm.cmd --prefix apps/desktop/ui run typecheck
npm.cmd --prefix apps/desktop/ui test -- --maxWorkers=3
```

Если команда завершается ошибкой, исправьте причину перед сборкой. Отдельно проверяйте бюджет отрисовки без параллельной нагрузки на процессор.

```powershell
$env:PERF = '1'
npm.cmd --prefix apps/desktop/ui test -- src/operator/__tests__/operator.test.tsx --maxWorkers=1
Remove-Item Env:PERF
```

Для симуляций используйте тестовые данные. Встроенный сервер запускается на этом компьютере. Браузерные проверки используют локальную имитацию команд приложения. Тест силы удара запускает отдельный локальный приёмник и проверяет повторную отправку после перезапуска.

```powershell
py -m pip install playwright==1.60.0 markdown-it-py==4.0.0
py scripts/competition-e2e.py
py scripts/power-sync-e2e.py
py -X utf8 scripts/physical-rehearsal.py
```

Метрики экрана и снимки сохраняются в `target/competition-e2e`. Если порт 4179 занят, передайте `--port 4180`. Сценарий `physical-rehearsal.py` дополнительно прогоняет сквозную репетицию с имитацией внешней панели, телефонных пультов и поворота экрана (подробности и границы имитации — в [qa-hardware-rehearsal.md](qa-hardware-rehearsal.md)). В CI также выполняется `cargo deny check licenses`. Версии инструментов и последовательность шагов смотрите в [ci.yml](../.github/workflows/ci.yml).

## Сборка установщика x64

Сначала соберите интерфейс. Для установки нужен NSIS с командой `makensis.exe`. Ниже получается локальный установщик без создания выпуска на GitHub.

```powershell
npm.cmd --prefix apps/desktop/ui run build
if ($LASTEXITCODE) { throw 'UI build failed' }
cargo build --release --locked --target x86_64-pc-windows-msvc -p champtkd-desktop --features tauri/custom-protocol
if ($LASTEXITCODE) { throw 'Application build failed' }
$version = (Get-Content apps/desktop/ui/package.json -Raw | ConvertFrom-Json).version
$root = (Get-Location).Path
$dir = (New-Item -ItemType Directory -Force target/release-assets).FullName
$app = Get-Item "$root\target\x86_64-pc-windows-msvc\release\champtkd.exe"
if ($app.VersionInfo.ProductVersion -ne $version) { throw 'Application version mismatch' }
$setup = Join-Path $dir "ChampTKD-$version-setup-x64.exe"
$nsis = (Get-Command makensis.exe -ErrorAction SilentlyContinue).Source
if (!$nsis) { $nsis = "$env:LOCALAPPDATA\tauri\NSIS\makensis.exe" }
if (!(Test-Path -LiteralPath $nsis)) { $nsis = "C:\Program Files (x86)\NSIS\makensis.exe" }
& $nsis "/DAPP_VERSION=$version" "/DREPO_ROOT=$root" "/DAPP_EXE=$($app.FullName)" "/DOUTPUT=$setup" apps/desktop/installer/windows.nsi
if ($LASTEXITCODE) { throw 'NSIS failed' }
Get-FileHash -LiteralPath $setup
```

При изменении версии синхронизируйте `Cargo.toml`, пакеты рабочего пространства в `Cargo.lock`, оба файла `package.json` вместе с их `package-lock.json`, а также явно указанные номера версии в [README.md](../README.md), [docs/README.md](README.md), [docs/live-power-vk.md](live-power-vk.md), [docs/development.md](development.md) и главах [docs/guide/](guide/README.md). Проверьте [журнал изменений](../CHANGELOG.md). [Публикация](../.github/workflows/release.yml) запускается по тегу вида `vX.Y.Z` или вручную. Ветка `main` запускает CI. Отдельный тег для локальной проверки не нужен.

## Обновление документации

1. Сверьте русские подписи с [ru.json](../apps/desktop/ui/src/locales/ru.json) и английские с [en.json](../apps/desktop/ui/src/locales/en.json). Проверьте доступность кнопок для каждой роли и порядок сохранения.
2. После сборки UI выполните `node scripts/capture-guide-screenshots.mjs`. Для предварительного просмотра задайте переменную `CHAMPTKD_GUIDE_OUT` с путём к отдельной папке. Просмотрите все снимки перед заменой. В них должны быть только демонстрационные данные.
3. Дополнительные кадры берите из `target/competition-e2e` после успешного прогона. Для `quick-draft.png` используется `draft-1024.png`. Для `monitor.png`, `minimum-manual.png`, `en-hardware.png` и обоих `stage-*.png` оставьте исходные имена.
4. Соберите автономный файл командой `py scripts/build-guide.py` и проверьте `py scripts/check-guide.py`. Они используют зависимости из раздела симуляций. Файлы лежат в `target/release-assets`. Проверьте печать памятки и ссылки при отключённой сети.
5. Сохраняйте историю в отчётах о прежних версиях. Укажите актуальные результаты в отдельном отчёте и добавьте ссылку на него в [оглавление](README.md).
