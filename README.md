# ChampTKD

Переписывание с нуля программы проведения соревнований по таэквон-до ИТФ («ТВД» / `twd.exe`, Delphi + MySQL 4.0.16, ~2010–2013) под современное железо и ОС.

Старая система разобрана и задокументирована в `docs/legacy/` — начинать читать с `docs/legacy/00-overview.md`.

```
docs/legacy/         спецификация старой системы (архитектура, БД, протоколы, железо, план)
legacy/reference-data/  справочники из старой БД (типы узлов, атрибуты, возрастные схемы, регионы) в UTF-8 TSV
legacy/manuals/      оригинальные инструкции, сконвертированные в txt
legacy/tools/        bat-файлы запуска старой программы и выгрузки её БД
```

Оригинал программы лежит вне репозитория: `C:\ПрограммаTWD` (рабочая копия) и `E:\` (старая копия с большим архивом соревнований). Полные выгрузки таблиц с персональными данными — в `C:\ПрограммаTWD\dump`, в репо не кладём.

## Сборка

Требования: Rust (stable, см. `rust-toolchain.toml`; цели `x86_64-pc-windows-msvc` и `i686-pc-windows-msvc` подтягиваются автоматически), Node.js с npm и MSVC Build Tools.

```
npm --prefix apps/desktop/ui ci      # интерфейс (отдельный пакет apps/desktop/ui)
npm --prefix apps/desktop/ui run build # cargo собирает приложение только при наличии ui/dist
cargo test --workspace
cd apps/desktop
npm ci            # инструменты Tauri (пакет apps/desktop)
npm run tauri dev
```

Лицензии зависимостей: `THIRD-PARTY-NOTICES.txt` лежит в репозитории и входит в установщик вместе с `LICENSE` и `NOTICE`. После изменения зависимостей (`Cargo.lock`, `apps/desktop/ui/package-lock.json`) обновите его: `cargo install cargo-about --version 0.9.3 --locked --features cli`, затем `node scripts/third-party-notices.mjs`. CI проверяет актуальность файла и запрещённые лицензии npm.

Минимальная версия Windows: Windows 10 (версия 1709 и новее) или Windows Server 2016; Windows 7 и 8 в первую версию сознательно не входят. Источники: список поддерживаемых систем WebView2 (learn.microsoft.com/microsoft-edge/webview2) и таблица tier 1 целей Rust `x86_64-pc-windows-msvc` и `i686-pc-windows-msvc` («Windows 10+», doc.rust-lang.org/rustc/platform-support.html); документация Tauri 2 заявляет Windows 7+, но это ограничивается двумя предыдущими источниками.
