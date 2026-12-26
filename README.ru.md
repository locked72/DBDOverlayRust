<h1 align="center">
  <img src="docs/media/banner.jpg" alt="DBD Overlay Suite" width="100%">
</h1>

<p align="center">
  <b>Нативный оверлей и автоматизация для Dead by Daylight на Rust под Windows с GPU Liquid Glass.</b><br>
  Только внешний анализ экрана — без инжекта в игру, 0% CPU в простое, полный интерфейс RU и EN.
</p>

<p align="center">
  <a href="https://github.com/locked72/DBDOverlayRust/releases/latest/download/DBDOverlaySuite-Portable.zip"><img src="docs/media/download-ru.svg" alt="Скачать последнюю Portable-версию для Windows" width="236" height="44"></a>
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

### Живой GPU Liquid Glass в Dead by Daylight

![Живое GPU-преломление Liquid Glass и карта коллаутов в Dead by Daylight](docs/media/liquid-glass-ingame.gif)

*Нативный рендер D3D11 + DirectComposition + Zero-Copy WGC поверх Dead by Daylight (работает в такт VBlank до 165 Гц с GPU-приоритетом `-1`, не добавляя инпут лага в игре).*

### Оверлеи в матче (Коллауты · Liquid Glass Pablo · Перки тиммейтов)

![Матч Dead by Daylight: схема Disturbed Ward, таймер погони Pablo в стиле Liquid Glass и перки тиммейтов](docs/media/in-game.jpg)

*Полный HUD в матче: схема коллаутов Disturbed Ward, таймер погони Pablo с оптическим стеклом и компактные 2×2 перки тиммейтов рядом с портретами.*

### Интерфейс приложения (v5.0.0)

| AutoBloodWeb и очередь приоритетов | Liquid Glass, откат версии и настройки |
| :---: | :---: |
| ![DBD Overlay Suite v5.0.0 AutoBloodWeb и очередь приоритетов](docs/media/application.jpg) | ![DBD Overlay Suite v5.0.0 Liquid Glass, откат версии, ярлык на рабочий стол и настройки](docs/media/liquid-glass-settings.jpg) |

| SWF Пати (E2EE-синхронизация) | Интерактивное обучение при первом запуске |
| :---: | :---: |
| ![DBD Overlay Suite v5.0.0 SWF Пати](docs/media/swf-party.jpg) | ![DBD Overlay Suite v5.0.0 интерактивное обучение при первом запуске](docs/media/tutorial-onboarding.jpg) |

---

## Все возможности

| Модуль | Что умеет |
| --- | --- |
| **Нативный GPU Liquid Glass** | Встроенный рендер на Direct3D 11 + DirectComposition + Zero-Copy WGC с живым преломлением и Dual-Kawase размытием на всех оверлеях (1v1, Pablo, Винстрик, Порчи, DS, Карта, Перки тиммейтов, SWF) и ползунками оптики. Без Electron и WebView2. |
| **Карта и коллауты** | Автодетект карты по заставке матча и строке в Tab через нативный WinRT `Windows.Media.Ocr` и локальный нейросетевой OCR-фолбэк (4K и 32:9). Каталоги LucaFontanot и Hens333, анимированные GIF-карты с этажами, офлайн-кэш, поворот `0°/90°/180°/270°` и привязка к углам. |
| **Перки тиммейтов** | Считывает ромбы перков по короткому нажатию Tab, сопоставляет с каталогом и закрепляет иконки у портретов тиммейтов (в ряд или компактным ромбом 2×2). Переживает перекрытие портретов, фильтры/растяжение и дубликаты персонажей через сопоставление ников. |
| **SWF Пати (E2EE)** | Комната по 6-значному коду со сквозным шифрованием: мгновенно синхронизирует карту, раскрытые порчи, перки по Tab и статус погони тиммейтов (мини-оверлей + эконом-режим гостя без локального OCR). |
| **Pablo и трекер порч (Hex)** | Авто-таймер твоей погони за сурва по HUD (или вручную), разбивка «до 1-го хита / после», история 3 последних погонь и автодетект раскрытых порч на разных языках с 4 стилями шрифта. |
| **Таймер 1v1** | Раунды и счёт двух игроков, авто-взведение в матче, авто-старт по `Ctrl` / `ЛКМ`, авто-стоп при падении/поднятии/повесе и защита от ложного старта в лобби (включая 21:9 и 32:9). |
| **Decisive Strike (60с)** | Отсчёт после снятия с крюка в стиле ромба перка с радиальным прогрессом или капсул. Мгновенно останавливается при проке осколка, сбросе или спасении и блокирует второй повес после срабатывания. |
| **Винстрик и прицел** | Карточки серий с портретами киллеров/сурвов (наборы Classic и Competitive, рекорд/WR, W/L% за сессию) и пиксельно точный прицел по центру экрана (6 форм, обводка, точка, точный RGBA-цвет). |
| **AutoBloodWeb** | Визуальный сканер на 1 073 предмета/аддона/подношения, перетаскиваемая очередь приоритетов, планировщик Дейкстры, авто-покупка центра, Авто-Престиж (ур. 50), лимит уровней, подсветка сканера и экстренный стоп (`F9` или движение мыши). |
| **Профили, Редактор HUD и выравнивание** | Готовые профили (**Паблик Сурв / Паблик Киллер / 1v1**), **Редактор HUD** и **Позиции** (`Ctrl+Shift+E`) с магнитными направляющими в стиле PowerPoint/Figma (`Alt` — без привязки), 6-шаговое обучение при первом запуске, отключаемые рекомендации, скрытие от OBS (`WDA_EXCLUDEFROMCAPTURE`) и полный интерфейс **RU / EN**. |
| **Оптимизация, откат и ярлык** | **`0% CPU`** в простое и под игрой, единый DirectComposition-композитор, аппаратный захват DXGI с fallback на GDI, автообновляемый ярлык на рабочий стол и автообновление с проверкой SHA-256 и кнопкой **«Откат версии»** на предыдущий релиз. |

> Pablo и таймер 1v1 делят общий верхний слот — включение одного автоматически отключает другой.

---

## Установка на Windows

### Способ 1: Готовый Portable-архив (рекомендуется)

1. Скачай [**DBDOverlaySuite-Portable.zip**](https://github.com/locked72/DBDOverlayRust/releases/latest/download/DBDOverlaySuite-Portable.zip) со страницы [последнего релиза](https://github.com/locked72/DBDOverlayRust/releases/latest).
2. Нажми ПКМ по архиву → **«Извлечь всё…»** в обычную папку с правами записи (папка `assets` должна остаться рядом с `DBDOverlaySuite.exe`).
3. Запусти **`DBDOverlaySuite.exe`** (если DBD запущена от имени администратора и нужны клики AutoBloodWeb — используй **`run-admin.bat`**).
4. Открой **Настройки и бинды**:
   - Выбери язык (**Русский** / **English**) и тему (**Google UI** или **Liquid Glass**).
   - Выстави **Масштаб HUD в DBD** и **Масштаб UI в DBD** точно такими же, как в настройках игры (70%–100%).
   - При желании нажми **«Создать ярлык»** (обновляется автоматически) или повторно запусти **«Обучение по оверлею»**.
5. Нажми **«Редактор HUD»** (или **`Ctrl+Shift+E`** для режима **«Позиции»**), чтобы расставить виджеты с умным выравниванием (удержание **`Alt`** отключает привязку), затем нажми **«Готово»**.

#### Встроенное автообновление и откат версии
Открой **Настройки и бинды → Обновления → Проверить обновления** (или прими уведомление при запуске) для обновления, либо нажми **«Откат версии»** для возврата на предыдущий стабильный релиз с GitHub. Приложение потоково скачает архив, сверит SHA-256 через Windows `BCrypt` и безопасно заменит файлы с авто-восстановлением при ошибке. Все настройки сохраняются в `%APPDATA%\DBDOverlaySuite`.

### Способ 2: Сборка из исходников

Требуется **Rust (stable, `x86_64-pc-windows-gnu` или `x86_64-pc-windows-msvc`)** под Windows 10/11 x64.

```powershell
git clone https://github.com/locked72/DBDOverlayRust.git
cd DBDOverlayRust
powershell -NoProfile -ExecutionPolicy Bypass -File .\build.ps1
```

Скрипт соберёт релизный `DBDOverlaySuite.exe` и упакует `dist\DBDOverlaySuite-Portable.zip`.

### Системные требования

- **Windows 10 (1903+) или Windows 11, x64** с поддержкой Direct3D 11.
- Рекомендуется режим **«Без рамки» (Borderless)** в Dead by Daylight (полноэкранный DX12 с оптимизациями Windows также поддерживается).
- Установленный **языковой пакет Windows OCR** под язык твоей игры (RU / EN) для распознавания карт и порч.
- Интернет нужен только для проверки обновлений и скачивания новых схем (сохранённые в кэше карты работают офлайн).

---

## Горячие клавиши по умолчанию

| Модуль | Сочетания |
| --- | --- |
| **Профили режимов** | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd> переключить профиль (когда активна DBD) |
| **Расположение виджетов** | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>E</kbd> режим перемещения / фиксация |
| **AutoBloodWeb** | <kbd>F8</kbd> старт/пауза · <kbd>F9</kbd> экстренный стоп · <kbd>Ctrl</kbd>+<kbd>F10</kbd> подсветка сканера |
| **Карта и коллауты** | <kbd>Ctrl</kbd>+<kbd>H</kbd> показать/скрыть · <kbd>Ctrl</kbd>+<kbd>R</kbd> поворот · <kbd>Ctrl</kbd>+<kbd>F8</kbd> считать сейчас · <kbd>Ctrl</kbd>+<kbd>F1</kbd> сменить автора |
| **Перки тиммейтов** | <kbd>Tab</kbd> считать табло в матче · <kbd>Ctrl</kbd>+<kbd>F9</kbd> показать/скрыть |
| **Таймер 1v1** | <kbd>F6</kbd> видимость · <kbd>F5</kbd> старт/стоп · <kbd>Ctrl</kbd>+<kbd>F5</kbd> пауза · <kbd>F2</kbd> сброс раунда · <kbd>F3</kbd> отмена · <kbd>F4</kbd> смена игроков · <kbd>F11</kbd> сброс матча |
| **Decisive Strike** | <kbd>Ctrl</kbd>+<kbd>F6</kbd> видимость · <kbd>Alt</kbd>+<kbd>F6</kbd> демо/сброс |
| **Винстрик** | <kbd>Ctrl</kbd>+<kbd>F7</kbd> видимость · <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>↑</kbd> победа · <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>↓</kbd> поражение · <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>←</kbd> отмена |
| **Прицел** | <kbd>F10</kbd> видимость |

Все бинды переназначаются во вкладке **Настройки и бинды**.

---

## Пользовательские портреты Competitive

Открой **Винстрик и прицел → Тема карточки → Classic (Портрет)** и выбери набор **Competitive**.
Чтобы добавить свои портреты, положи PNG/WebP с прозрачным фоном и файл `manifest.json` в папку `portrait-packs/competitive` рядом с `DBDOverlaySuite.exe` (папка сохраняется при автообновлении), затем нажми **«Перечитать пакет»**.

---

## Частые вопросы (FAQ)

**Безопасно ли это для Easy Anti-Cheat (EAC)?**  
Оверлей не делает инжект DLL, не перехватывает API игры и не читает память процесса. Он анализирует только видимые пиксели экрана (штатные Windows DXGI/WGC) и рисует отдельные окна Windows поверх игры.

**Что делать, если пропустило заставку карты?**  
Нажми **Tab** в матче (при включённом детекте по Tab), нажми **Ctrl+F8**, пока название карты на экране, либо выбери карту вручную во вкладке **Карта и коллауты**.

**Почему не определились перки или текст?**  
Проверь, что **Масштаб HUD** и **Масштаб UI** в настройках оверлея совпадают с настройками в самой DBD, и что в Windows установлен языковой пакет OCR для языка игры.

---

## Благодарности и лицензии

- [Azazel-no и участники AutoBloodWeb](https://github.com/Azazel-no/AutoBloodWeb) — алгоритмы Bloodweb и оверлеев ([MIT License](https://github.com/Azazel-no/AutoBloodWeb/blob/main/LICENSE)).
- [LucaFontanot и авторы карт](https://github.com/LucaFontanot/dbd-map-overlay) + **Hens333** — схемы коллаутов и каталог карт ([Apache-2.0 License](https://github.com/LucaFontanot/dbd-map-overlay/blob/main/LICENSE)).
- [flexeykinDev и участники DBD Perk Randomizer](https://github.com/flexeykinDev/dbd-perk-randomizer/tree/main/data) — двуязычная база названий RU/EN.
- [Dead by Daylight Wiki](https://deadbydaylight.wiki.gg/) — справочные изображения перков.

DBD Overlay Suite — независимый фанатский проект. Dead by Daylight и игровые ассеты принадлежат Behaviour Interactive Inc.

---
*Последний релиз: **v5.0.0** — создано на Rust с помощью Google Antigravity (Gemini).*
