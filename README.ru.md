<h1 align="center">
  <img src="docs/media/banner.jpg" alt="DBD Overlay Suite" width="100%">
</h1>

<p align="center">
  <b>Нативный оверлей и автоматизация для Dead by Daylight на Rust под Windows.</b><br>
  Только внешний анализ экрана — без инжекта в игру, ~0% CPU в простое, полный интерфейс RU и EN.
</p>

<p align="center">
  <a href="https://github.com/locked72/DBDOverlayRust/releases/latest/download/DBDOverlaySuite-Portable.zip"><img src="docs/media/download-ru.svg" alt="Скачать последнюю Portable-версию для Windows" width="276" height="44"></a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/built_with-Rust-393d45?style=flat-square&amp;logo=rust" alt="Написано на Rust">
  <img src="https://img.shields.io/badge/GPU-D3D11_%2B_DirectComposition-393d45?style=flat-square" alt="D3D11 + DirectComposition">
  <img src="https://img.shields.io/badge/platform-Windows_10%2F11_x64-393d45?style=flat-square" alt="Windows x64">
  <a href="https://github.com/locked72/DBDOverlayRust/releases/latest"><img src="https://img.shields.io/github/v/release/locked72/DBDOverlayRust?style=flat-square&amp;color=9b303c" alt="Последний релиз"></a>
  <a href="https://github.com/locked72/DBDOverlayRust/releases"><img src="https://img.shields.io/github/downloads/locked72/DBDOverlayRust/total?style=flat-square&amp;color=393d45" alt="Скачивания релизов"></a>
</p>

<p align="center"><a href="README.md">English</a> · <b>Русский</b> · <a href="https://github.com/locked72/DBDOverlayRust/releases/latest">Список изменений</a> · <a href="https://github.com/locked72/DBDOverlayRust/issues">Обратная связь</a></p>

---

## Демонстрация

### Новые дизайны (Beta) — v5.1.0

| Тихий Графит (Beta) · Поиск и сброс HUD | OverlayTools Control Panel (Beta) |
| :---: | :---: |
| ![DBD Overlay Suite v5.1.0 Тихий Графит Beta, поиск функций Ctrl+K и быстрый сброс позиций](docs/media/quiet-graphite-beta-ru.jpg) | ![DBD Overlay Suite v5.1.0 OverlayTools Beta панель и таймеры событий](docs/media/overlaytools-beta-ru.jpg) |

*Темы **«Тихий Графит»** и **«OverlayTools»** — новые опциональные дизайны в статусе **Beta**. Переключить можно в любой момент в **Настройках → Тема интерфейса** (по умолчанию остаётся **Google UI**).*

### Классический интерфейс приложения

| Auto Bloodweb и очередь приоритетов | Liquid Glass, откат версии и настройки |
| :---: | :---: |
| ![DBD Overlay Suite Auto Bloodweb и очередь приоритетов](docs/media/application.jpg) | ![DBD Overlay Suite Liquid Glass, откат версии, ярлык на рабочий стол и настройки](docs/media/liquid-glass-settings.jpg) |

| SWF Пати (настройка комнаты) | Интерактивное обучение при первом запуске |
| :---: | :---: |
| ![DBD Overlay Suite SWF Пати](docs/media/swf-party.jpg) | ![DBD Overlay Suite интерактивное обучение при первом запуске](docs/media/tutorial-onboarding.jpg) |

### Умные направляющие выравнивания (Редактор HUD и Позиции)

![Магнитные направляющие выравнивания: центр экрана, края, равные отступы и дистанция в пикселях](docs/media/smart-guides-ru.jpg)

*Выравнивание в стиле PowerPoint/Figma по центру экрана и окна игры, краям и центрам соседних виджетов, равным отступам, панели задач и безопасному отступу `16 px`. Удержание **`Alt`** временно отключает привязку; вне перетаскивания нагрузка `0`.*

---

## Все возможности

| Модуль | Что умеет |
| --- | --- |
| **Темы: Google UI, Liquid Glass, Тихий Графит (Beta) и OverlayTools (Beta)** | По умолчанию используется лёгкая тема **Google UI**. **Liquid Glass** добавляет опциональное оптическое стекло D3D11 + DirectComposition + Zero-Copy WGC (выкл. по умолчанию). **Тихий Графит (Beta)** — монохромный интерфейс, безрамочные оверлеи и приглушение Pablo в покое. **OverlayTools (Beta)** — панель в стиле Obsidian: 7 тем 1v1, 28 акцентов, 7 тем винстрика + рекорды 45 киллеров / All-Killers / Copycat, 14 таймеров событий + кастомные таймеры, колёса рандомайзера киллеров и сурвов, Win/Loss, табло, скримы, турнир, трансляция, обратный отсчёт, таблица DBDLeague, прозрачная карта и своя папка, режим удержания прицела и коды пресетов, запись биндов на Mouse4/Mouse5. Без Electron и WebView2. |
| **Карта и коллауты** | Автодетект карты по заставке матча и строке в `Tab` через нативный WinRT `Windows.Media.Ocr` со встроенным офлайн-фолбэком RTen PaddleOCR для RU/EN (работает в 4K и 32:9). Каталоги LucaFontanot и Hens333, анимированные GIF/WebP/APNG-карты с этажами, офлайн-кэш, поворот `0°/90°/180°/270°`, привязка к углам и авто-скрытие в эндгейме. |
| **Перки тиммейтов** | Считывает ромбы перков по короткому нажатию `Tab`, сопоставляет с библиотекой из 180 перков и закрепляет иконки у портретов тиммейтов (в ряд или компактным ромбом 2×2). Переживает перекрытие портретов, фильтры, растяжение и дубликаты персонажей через сопоставление ников. |
| **SWF Пати** | Встроенные облачные комнаты со сквозным шифрованием (E2EE) по 6-значному коду: синхронизируют карту, раскрытые порчи, перки по `Tab` и статус погони тиммейтов (мини-оверлей + эконом-режим гостя без локального OCR). Также доступны прямое подключение (LAN/Radmin/Tailscale) и свой WebSocket Relay (`wss://`). |
| **Pablo и трекер порч (Hex)** | Авто-таймер твоей погони за сурва по HUD (или вручную), разбивка «до 1-го хита / после», история 3 последних погонь и трекер 23 раскрытых порч на 15 языках игры с 4 стилями шрифта. |
| **1v1 Таймер** | Раунды и счёт двух игроков, авто-взведение в матче, авто-старт по `Ctrl` / `ЛКМ`, авто-стоп при падении/поднятии/повесе и защита от ложного старта в лобби (включая 21:9 и 32:9). |
| **Decisive Strike (60с)** | Отсчёт после снятия с крюка в стиле **«Ромб перка»** или **«Капсулы»**. Мгновенно останавливается при проке осколка, сбросе или спасении и блокирует второй повес после срабатывания. |
| **Винстрик и прицел** | 4 стиля карточек (**Flat Dark**, **Neon Border**, **Classic**, **Solo Q**), раздельные профили серий для Киллера и Сурва, встроенные наборы портретов Classic и Competitive (39 портретов), рекорд/WR и W/L% за сессию, плюс пиксельно точный прицел по центру экрана (6 форм, обводка, точка, свой RGBA-цвет). |
| **Auto Bloodweb** | Визуальный сканер на 1 073 предмета/аддона/подношения, перетаскиваемая очередь приоритетов, планировщик Дейкстры, авто-покупка центра, Авто-Престиж (ур. 50), лимит уровней, подсветка сканера и экстренный стоп (`F9` или движение мыши). |
| **Профили, поиск, Редактор HUD и выравнивание** | Готовые профили (**Паблик Сурв / Паблик Киллер / 1v1**), **Поиск функций (`Ctrl+K`)** и быстрый **Сброс позиций (`↺`)** в верхней панели, **Редактор HUD** и **Позиции** (`Ctrl+Shift+E`) с магнитными направляющими (`Alt` — без привязки), 6-шаговое обучение при первом запуске, умный **Масштаб интерфейса** (`Авто / 90%–150%` под 2K/4K без изменения настроек Windows), отключаемый тумблер **«Показывать рекомендации»**, 3 режима совместимости захвата OBS (`WDA_EXCLUDEFROMCAPTURE` / захват окна) и полный интерфейс **RU / EN**. |
| **Оптимизация, экран, откат и ярлык** | **`0 Гц`** для окна настроек в простое и под игрой (`~0%` CPU при закрытой DBD), единый DirectComposition-композитор, захват DXGI + GDI fallback, **«Разрешение и область игры»** (`Авто / 16:9 полосы / Весь экран / Растянутое / Своё`) для 4:3/5:4/16:10/HDR/ReShade, автообновляемый ярлык на рабочий стол и автообновление с проверкой SHA-256 и 2-шаговым **«Откатом версии»** на предыдущий совместимый релиз (`>= v4.6.0`). |

> Pablo и 1v1 Таймер делят общий верхний слот — включение одного автоматически отключает другой.

---

## Установка на Windows

### Способ 1: Готовый Portable-архив (рекомендуется)

1. Скачай [**DBDOverlaySuite-Portable.zip**](https://github.com/locked72/DBDOverlayRust/releases/latest/download/DBDOverlaySuite-Portable.zip) со страницы [последнего релиза](https://github.com/locked72/DBDOverlayRust/releases/latest).
2. Нажми ПКМ по архиву → **«Извлечь всё…»** в обычную папку с правами записи (папка `assets` должна остаться рядом с `DBDOverlaySuite.exe`).
3. Запусти **`DBDOverlaySuite.exe`** (если DBD запущена от имени администратора и нужны клики Auto Bloodweb — используй **`run-admin.bat`**).
4. Открой **Настройки и бинды**:
   - Выбери язык (**Русский** / **English**), тему (**Google UI**, **Liquid Glass**, **Тихий Графит (Beta)** или **OverlayTools (Beta)**) и при желании **Масштаб интерфейса** (**Авто** по умолчанию под 2K/4K или вручную `90%–150%`).
   - Выстави **Масштаб HUD в DBD** (`70%–100%`) и **Масштаб UI в DBD** (`70%–105%`) точно такими же, как в настройках игры.
   - При желании нажми **«Создать ярлык»** (обновляется автоматически), переключи **«Показывать рекомендации»** или запусти **«Обучение по оверлею» → «Запустить обучение»**.
5. Нажми **«Редактор HUD»** (или **`Ctrl+Shift+E`** для режима **«Позиции»**), чтобы расставить виджеты с умным выравниванием (удержание **`Alt`** отключает привязку), затем нажми **«Готово»**.

#### Встроенное автообновление и откат версии
Открой **Настройки и бинды → Обновления → Проверить обновления** (или прими уведомление при запуске) для обновления, либо нажми **«Откат версии» → «Откатиться и перезапустить»** для возврата на предыдущий совместимый стабильный релиз с GitHub (`>= v4.6.0`). Приложение потоково скачает архив, сверит SHA-256 через Windows `BCrypt` и безопасно заменит файлы с авто-восстановлением при ошибке. Все настройки сохраняются в `%APPDATA%\DBDOverlaySuite`.

### Способ 2: Сборка из исходников

Требуется **Rust (stable, рекомендуется `x86_64-pc-windows-msvc`)** под Windows 10/11 x64. *(Для `x86_64-pc-windows-gnu` нужны `ld.lld` и `llvm-dlltool` в `PATH`.)*

```powershell
git clone https://github.com/locked72/DBDOverlayRust.git
cd DBDOverlayRust
powershell -NoProfile -ExecutionPolicy Bypass -File .\build.ps1
```

Скрипт соберёт релизный `DBDOverlaySuite.exe` и упакует `dist\DBDOverlaySuite-Portable.zip` (флаг `-Offline` использует локальный кэш Cargo без интернета).

### Системные требования

- **Windows 10 (1903+) или Windows 11, x64** с поддержкой Direct3D 11 (для скрытия от OBS `WDA_EXCLUDEFROMCAPTURE` нужна **Windows 10 2004+**).
- Рекомендуется режим **«Без рамки» (Borderless)** в Dead by Daylight (полноэкранный DX12 с оптимизациями Windows также поддерживается).
- **OCR:** языковой пакет Windows OCR рекомендуется для максимальной скорости и нужен для языков игры кроме RU/EN; для **RU/EN** при отсутствии пакета автоматически скачивается встроенный офлайн-фолбэк RTen PaddleOCR (`~9.8 МБ`, без прав администратора).
- **Интернет:** нужен только для проверки обновлений/отката, обновления индекса и загрузки некэшированных карт, опциональных облачных комнат SWF Пати (E2EE) и разового скачивания встроенной модели OCR (сохранённые карты и локальные модули работают офлайн).

---

## Горячие клавиши по умолчанию

| Модуль | Сочетания |
| --- | --- |
| **Поиск функций** | <kbd>Ctrl</kbd>+<kbd>K</kbd> быстрый поиск по модулям и настройкам |
| **Профили режимов** | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd> переключить профиль (когда активна DBD) |
| **Позиции** | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>E</kbd> разблокировать / зафиксировать перетаскивание |
| **Auto Bloodweb** | <kbd>F8</kbd> старт/пауза · <kbd>F9</kbd> экстренный стоп · <kbd>Ctrl</kbd>+<kbd>F10</kbd> подсветка сканера |
| **Карта и коллауты** | <kbd>Ctrl</kbd>+<kbd>H</kbd> показать/скрыть · <kbd>Ctrl</kbd>+<kbd>R</kbd> поворот · <kbd>Ctrl</kbd>+<kbd>F8</kbd> считать сейчас · <kbd>Ctrl</kbd>+<kbd>F1</kbd> сменить автора |
| **Перки тиммейтов** | <kbd>Tab</kbd> считать табло в матче (фиксировано) · <kbd>Ctrl</kbd>+<kbd>F9</kbd> показать/скрыть |
| **1v1 Таймер** | <kbd>F6</kbd> видимость · <kbd>F5</kbd> старт/стоп · <kbd>Ctrl</kbd>+<kbd>F5</kbd> пауза · <kbd>F2</kbd> сброс раунда · <kbd>F3</kbd> отмена · <kbd>F4</kbd> смена игроков · <kbd>F11</kbd> сброс матча |
| **Decisive Strike** | <kbd>Ctrl</kbd>+<kbd>F6</kbd> видимость · <kbd>Alt</kbd>+<kbd>F6</kbd> демо/сброс |
| **Винстрик** | <kbd>Ctrl</kbd>+<kbd>F7</kbd> видимость · <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>↑</kbd> победа · <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>↓</kbd> поражение · <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>←</kbd> отмена |
| **Прицел** | <kbd>F10</kbd> видимость |

Все бинды, кроме `Tab` (привязан к внутриигровому табло DBD), переназначаются во вкладке **Настройки и бинды**.

---

## Пользовательские портреты Competitive

Открой **Винстрик и прицел → Тема карточки → Classic** (или **Solo Q**) и выбери **Набор портретов → Competitive** (39 портретов уже вшиты в `assets/portrait-packs/competitive/`).
Чтобы заменить встроенный набор своими портретами, скопируй `assets/portrait-packs/competitive/manifest.json` (`schema_version: 1`) и свои PNG/WebP с прозрачным фоном в папку `portrait-packs/competitive` рядом с `DBDOverlaySuite.exe` (папка сохраняется при автообновлении), затем нажми **«Перечитать пакет»**.

---

## Частые вопросы (FAQ)

**Безопасно ли это для Easy Anti-Cheat (EAC)?**  
Оверлей не делает инжект DLL, не перехватывает API игры и не читает память процесса. Он анализирует только видимые пиксели экрана (штатные Windows DXGI/WGC), рисует отдельные окна Windows поверх игры и (только при явном запуске Auto Bloodweb) отправляет стандартные клики мыши Windows (`SendInput`).

**Что делать, если пропустило заставку карты?**  
Нажми **Tab** в матче (при включённом детекте по Tab), нажми **Ctrl+F8**, пока название карты на экране, либо выбери карту вручную во вкладке **Карта и коллауты**.

**Почему не определились перки или текст?**  
Проверь, что **Масштаб HUD**, **Масштаб UI** и **Разрешение и область игры** (`Авто / 16:9 полосы / Растянутое / Своё`) в **Настройках и биндах** совпадают с игрой, и что доступен языковой пакет Windows OCR или встроенная модель RU/EN OCR.

---

## Благодарности и лицензии

- [Azazel-no и участники AutoBloodWeb](https://github.com/Azazel-no/AutoBloodWeb) — алгоритмы Bloodweb и оверлеев ([MIT License](https://github.com/Azazel-no/AutoBloodWeb/blob/main/LICENSE)).
- [LucaFontanot и авторы карт](https://github.com/LucaFontanot/dbd-map-overlay) — схемы коллаутов и каталог карт ([Apache-2.0 License](https://github.com/LucaFontanot/dbd-map-overlay/blob/main/LICENSE)).
- [Hens333](https://hens333.com/callouts) — турнирные схемы коллаутов карт.
- [PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR) и [RTen](https://github.com/robertknight/rten) — офлайн нейросетевые модели OCR (`monkt/paddleocr-onnx`, Apache-2.0) и движок инференса на Rust.
- [flexeykinDev и участники DBD Perk Randomizer](https://github.com/flexeykinDev/dbd-perk-randomizer/tree/main/data) — двуязычная база названий RU/EN.
- [Dead by Daylight Wiki](https://deadbydaylight.wiki.gg/) — справочные изображения перков.

DBD Overlay Suite — независимый фанатский проект. Dead by Daylight и игровые ассеты принадлежат Behaviour Interactive Inc.

---
*Последний релиз: **v5.1.0** — создано на Rust с помощью Google Antigravity (Gemini).*
