# Архив проекта ChampTKD

[Действующая документация](README.md) · [Инструкции для турнира](guide/README.md)

Здесь собраны источники для разбора прошлых версий. Даты, результаты проверок и исходные тексты сохранены. Для турнира используйте текущие инструкции. Перед работой со старыми файлами сделайте отдельную копию.

## Предыдущая версия

- [Проверка 1.2.0 и замеры экранов](qa-1.2.0.md)
- [История версий](../CHANGELOG.md)

## Планы, приёмка и аудиты

- [2026-11-05 · Stage 0 — Project Scaffold Implementation Plan](plans/2026-11-05-stage-0-scaffold.md)
- [2026-11-05 · Stage 1 — Domain Core Implementation Plan](plans/2026-11-05-stage-1-domain-core.md)
- [2026-11-05 · Stage 2a — Bout Engine, Rules Layer, Emulator and Journal Implementation Plan](plans/2026-11-05-stage-2a-bout-engine.md)
- [2026-11-06 · Stages 2b and 3 — Mat and Scoreboard Implementation Plan](plans/2026-11-06-stage-2b-3-mat-and-board.md)
- [2026-11-06 · Stage 2b — Rachok Device Adapter Implementation Plan](plans/2026-11-06-stage-2b-rachok-adapter.md)
- [2026-11-15 · Этап 4 — секретариат: проверка перед показом](plans/2026-11-15-stage-4-acceptance.md)
- [2026-11-16 · Исполненные позитивные и негативные сценарии](plans/2026-11-16-executed-integration-audit.md)
- [2026-11-16 · Работа без прибора: коды, результаты и статистика](plans/2026-11-16-offline-results-and-statistics.md)
- [2026-11-16 · Повторный аудит ChampTKD](plans/2026-11-16-program-audit.md)
- [2026-11-23 · ChampTKD — проверка после турнира 22 ноября](plans/2026-11-23-post-tournament-bughunt.md)

## Первоначальное описание приложения

- [2026-11-05 · ChampTKD — проект новой системы проведения соревнований по таэквон-до ИТФ](specs/2026-11-05-champtkd-design.md)

## Прототипы интерфейса в HTML

- [BoardSparring](design/BoardSparring.dc.html)
- [CallSheet](design/CallSheet.dc.html)
- [Operator](design/Operator.dc.html)
- [Secretary](design/Secretary.dc.html)
- [TulDraw](design/TulDraw.dc.html)

## Исследование прежней системы ТВД

- [Старая система ТВД — обзор](legacy/00-overview.md)
- [База данных `twd` (MySQL 4.0, MyISAM)](legacy/01-database.md)
- [Протокол большого табло (`twd_main` → `thekvando.exe`)](legacy/02-tablo-protocol.md)
- [Судейский комплекс «Рачок» (пульты судей)](legacy/03-judging-hardware.md)
- [Роли компьютеров и аргументы командной строки](legacy/04-network-roles.md)
- [План переписывания](legacy/05-rewrite-plan.md)
- [Инвентаризация функций `twd_main.exe` (по формам)](legacy/06-feature-inventory.md)
- [Статический анализ прошивки коммутатора «Рачок» (DA3)](legacy/07-firmware-analysis.md)
- [Правила предметной области и формы данных (выведено из старой БД)](legacy/08-domain-rules.md)
- [Правила судейства: что должна знать и уметь программа](legacy/09-judging-rules.md)
- [Разбор записей обмена с «Рачком», 06.11.2026](legacy/10-rachok-capture.md)

## Оригинальные инструкции ТВД

Эти файлы относятся к ТВД. Для ChampTKD сервер MySQL и старый загрузчик не требуются.

- [Network](../legacy/manuals/Network.txt)
- [Аргументы командной строки](../legacy/manuals/%D0%90%D1%80%D0%B3%D1%83%D0%BC%D0%B5%D0%BD%D1%82%D1%8B%20%D0%BA%D0%BE%D0%BC%D0%B0%D0%BD%D0%B4%D0%BD%D0%BE%D0%B9%20%D1%81%D1%82%D1%80%D0%BE%D0%BA%D0%B8.txt)
- [Загрузчик](../legacy/manuals/%D0%97%D0%B0%D0%B3%D1%80%D1%83%D0%B7%D1%87%D0%B8%D0%BA.txt)
- [Руководство по подключению](../legacy/manuals/%D0%A0%D1%83%D0%BA%D0%BE%D0%B2%D0%BE%D0%B4%D1%81%D1%82%D0%B2%D0%BE%20%D0%BF%D0%BE%20%D0%BF%D0%BE%D0%B4%D0%BA%D0%BB%D1%8E%D1%87%D0%B5%D0%BD%D0%B8%D1%8E.txt)
- [Установка ПО Базы](../legacy/manuals/%D0%A3%D1%81%D1%82%D0%B0%D0%BD%D0%BE%D0%B2%D0%BA%D0%B0%20%D0%9F%D0%9E%20%D0%91%D0%B0%D0%B7%D1%8B.txt)
- [Установка ПО](../legacy/manuals/%D0%A3%D1%81%D1%82%D0%B0%D0%BD%D0%BE%D0%B2%D0%BA%D0%B0%20%D0%9F%D0%9E.txt)
- [Формат загружаемого файла](../legacy/manuals/%D0%A4%D0%BE%D1%80%D0%BC%D0%B0%D1%82%20%D0%B7%D0%B0%D0%B3%D1%80%D1%83%D0%B6%D0%B0%D0%B5%D0%BC%D0%BE%D0%B3%D0%BE%20%D1%84%D0%B0%D0%B9%D0%BB%D0%B0.txt)
- [инструкция жеребьёвка](../legacy/manuals/%D0%B8%D0%BD%D1%81%D1%82%D1%80%D1%83%D0%BA%D1%86%D0%B8%D1%8F%20%D0%B6%D0%B5%D1%80%D0%B5%D0%B1%D1%8C%D1%91%D0%B2%D0%BA%D0%B0.txt)

## Запись обмена со старой системой

- [Запись обмена старой программы с «Рачком»: что закрыто и что проверить](../legacy/tools/com-sniff-scenario.md)
