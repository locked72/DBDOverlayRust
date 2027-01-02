//! Theme-independent Russian / English UI and overlay localization helpers.

use crate::config::UiLang;

#[inline]
#[allow(dead_code)]
pub fn tr<'a>(lang: UiLang, ru: &'a str, en: &'a str) -> &'a str {
    lang.t(ru, en)
}

pub fn hotkey_title(id: &str, lang: UiLang) -> &'static str {
    if !lang.is_en() {
        for &(k, ru, _) in crate::config::HOTKEY_LIST {
            if k == id {
                return ru;
            }
        }
        return "";
    }
    match id {
        "edit" => "Move HUD Overlays (Unlock / Lock)",
        "profile_next" => "Profiles: Next Mode Profile",
        "bw_start_pause" => "Auto Bloodweb: Start / Pause",
        "bw_stop" => "Auto Bloodweb: Emergency STOP",
        "bw_preview" => "Auto Bloodweb: Scanner Debug Preview",
        "map_toggle" => "Map: Show / Hide Overlay",
        "map_rotate" => "Map: Rotate 90°",
        "map_detect_now" => "Map: Detect Name From Screen (OCR)",
        "map_next_creator" => "Map: Switch Map Creator",
        "swf_map_ping" => "SWF Map: Interactive Map Pins",
        "ds_toggle" => "Decisive Strike (60s): Show / Hide",
        "ds_test" => "Decisive Strike (60s): Demo Test / Reset",
        "tp_toggle" => "Teammate Perks: Show / Hide",
        "t_toggle" => "1v1 Timer: Show / Hide",
        "t_main" => "1v1 Timer: Start / Stop Chase",
        "t_pause" => "1v1 Timer: Pause / Resume",
        "t_reset_round" => "1v1 Timer: Reset Round (Arm)",
        "t_undo" => "1v1 Timer: Undo Round",
        "t_swap" => "1v1 Timer: Swap Players",
        "t_reset_match" => "1v1 Timer: Reset Match",
        "s_toggle" => "Winstreak: Show / Hide",
        "s_win" => "Winstreak: Win (+1)",
        "s_loss" => "Winstreak: Loss (Reset)",
        "s_undo" => "Winstreak: Undo (-1)",
        "s_screenshot" => "Winstreak: Capture Scoreboard Screenshot",
        "c_toggle" => "Crosshair: Show / Hide",
        _ => "",
    }
}

pub fn accent_name(idx: usize, lang: UiLang) -> &'static str {
    if !lang.is_en() {
        return crate::onevone::accent(idx).name;
    }
    const EN_NAMES: &[&str] = &[
        "Royal Blue (Default)",
        "Bubblegum Pink",
        "Coral Red",
        "Tangerine Orange",
        "Warm Gold",
        "Sunburst Yellow",
        "Emerald Green",
        "Lime Mint",
        "Cobalt Blue",
        "Sky Azure",
        "Cyan Ice",
        "Royal Purple",
        "Lavender Lilac",
        "Bronze Amber",
        "Slate Steel",
        "Silver Chrome",
        "Peach Salmon",
        "Aqua Teal",
        "Periwinkle Indigo",
        "Neon Magenta",
        "Seafoam Mint",
        "Apricot Sunset",
        "Pride Rainbow",
        "Dusty Rose",
        "Warm Cocoa",
        "Sage Forest",
        "Nordic Steel",
        "Dusk Violet",
    ];
    EN_NAMES[idx.min(EN_NAMES.len() - 1)]
}

pub fn rarity_label(rarity: &str, lang: UiLang) -> &'static str {
    match (lang, rarity) {
        (UiLang::En, "pink") => "Iridescent",
        (UiLang::En, "purple") => "Very Rare",
        (UiLang::En, "blue") => "Rare",
        (UiLang::En, "green") => "Uncommon",
        (UiLang::En, "yellow") => "Uncommon",
        (UiLang::En, "brown") => "Common",
        (UiLang::En, "event") => "Event",
        (UiLang::En, "perk") => "Perk",
        (UiLang::En, _) => "Item",
        (UiLang::Ru, "pink") => "Ультраредкий",
        (UiLang::Ru, "purple") => "Очень редкий",
        (UiLang::Ru, "blue") => "Редкий",
        (UiLang::Ru, "green") => "Необычный",
        (UiLang::Ru, "yellow") => "Необычный",
        (UiLang::Ru, "brown") => "Обычный",
        (UiLang::Ru, "event") => "Ивент",
        (UiLang::Ru, "perk") => "Перк",
        (UiLang::Ru, _) => "Предмет",
    }
}

/// Formats stored `"The Blight (Мор)"` strings cleanly per UI language without changing the canonical key.
pub fn format_character_name<'a>(raw: &'a str, lang: UiLang) -> &'a str {
    if !lang.is_en() {
        return raw;
    }
    match raw.find(" (") {
        Some(idx) if idx > 0 => raw[..idx].trim_end(),
        _ => raw,
    }
}

/// Formats lowercase Bloodweb killer catalog slugs (`"blight"`, `"dark_lord"`, `"terrifier"`)
/// into clean localized display labels while preserving the stored config slug untouched.
pub fn format_killer_slug(slug: &str, lang: UiLang) -> String {
    let known = match slug {
        "animatronic" => Some(("Аниматроник (Springtrap)", "The Animatronic")),
        "artist" => Some(("Художница (Artist)", "The Artist")),
        "blight" => Some(("Мор (Blight)", "The Blight")),
        "cannibal" => Some(("Каннибал (Bubba)", "The Cannibal")),
        "cenobite" => Some(("Сенобит (Pinhead)", "The Cenobite")),
        "clown" => Some(("Клоун (Clown)", "The Clown")),
        "dark_lord" => Some(("Тёмный Властелин (Dracula)", "The Dark Lord")),
        "deathslinger" => Some(("Стрелок (Deathslinger)", "The Deathslinger")),
        "demogorgon" => Some(("Демогоргон (Demogorgon)", "The Demogorgon")),
        "doctor" => Some(("Доктор (Doctor)", "The Doctor")),
        "dredge" => Some(("Грязь (Dredge)", "The Dredge")),
        "executioner" => Some(("Палач (Pyramid Head)", "The Executioner")),
        "first" => Some(("Первый (First)", "The First")),
        "ghost_face" => Some(("Гоуст Фейс (Ghost Face)", "The Ghost Face")),
        "ghoul" => Some(("Гуль (Kaneki)", "The Ghoul")),
        "good_guy" => Some(("Хороший парень (Chucky)", "The Good Guy")),
        "hag" => Some(("Ведьма (Hag)", "The Hag")),
        "hillbilly" => Some(("Деревенщина (Hillbilly)", "The Hillbilly")),
        "houndmaster" => Some(("Егерь (Houndmaster)", "The Houndmaster")),
        "huntress" => Some(("Охотница (Huntress)", "The Huntress")),
        "judgment" => Some(("Судия (Judgment)", "The Judgment")),
        "knight" => Some(("Рыцарь (Knight)", "The Knight")),
        "krasue" => Some(("Красуэ (Krasue)", "The Krasue")),
        "legion" => Some(("Легион (Legion)", "The Legion")),
        "lich" => Some(("Лич (Vecna)", "The Lich")),
        "mastermind" => Some(("Кукловод (Wesker)", "The Mastermind")),
        "nemesis" => Some(("Немезис (Nemesis)", "The Nemesis")),
        "nightmare" => Some(("Кошмар (Freddy)", "The Nightmare")),
        "nurse" => Some(("Медсестра (Nurse)", "The Nurse")),
        "oni" => Some(("Они (Oni)", "The Oni")),
        "onryo" => Some(("Онрё (Sadako)", "The Onryo")),
        "pig" => Some(("Свинья (Pig)", "The Pig")),
        "plague" => Some(("Чума (Plague)", "The Plague")),
        "shape" => Some(("Тень (Myers)", "The Shape")),
        "singularity" => Some(("Сингулярность (Singularity)", "The Singularity")),
        "skull_merchant" => Some(("Торговка черепами", "The Skull Merchant")),
        "slasher" => Some(("Слэшер (Slasher)", "The Slasher")),
        "spirit" => Some(("Дух (Spirit)", "The Spirit")),
        "terrifier" => Some(("Ужасающий (Art)", "The Terrifier")),
        "trapper" => Some(("Охотник (Trapper)", "The Trapper")),
        "trickster" => Some(("Трюкач (Trickster)", "The Trickster")),
        "twins" => Some(("Близнецы (Twins)", "The Twins")),
        "unknown" => Some(("Неведомое (Unknown)", "The Unknown")),
        "wraith" => Some(("Призрак (Wraith)", "The Wraith")),
        "xenomorph" => Some(("Ксеноморф (Xenomorph)", "The Xenomorph")),
        _ => None,
    };
    if let Some((ru, en)) = known {
        return lang.t(ru, en).to_string();
    }
    slug.split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Translates cached runtime status messages cleanly when the user switches UI language live.
pub fn localize_status(msg: &str, lang: UiLang) -> String {
    if !lang.is_en() || msg.is_empty() {
        return msg.to_string();
    }
    let trimmed = msg.trim();
    match trimmed {
        "Ожидание DBD" => return "Waiting for DBD".into(),
        "DBD запущен" => return "DBD Running".into(),
        "DBD в фокусе" => return "DBD Focused".into(),
        "Ожидание" | "Ожидание..." => return "Idle".into(),
        "Готов" => return "Ready".into(),
        "Авто-режим: ждём экран матча" => return "Auto: waiting for match HUD".into(),
        "Авто-режим: погоня идёт" => return "Auto: chase active".into(),
        "Авто-режим: ждём начала погони" => return "Auto: waiting for chase".into(),
        "Авто-режим: потеря рогов, проверка…" => return "Auto: verifying chase end…".into(),
        "Авто-режим: HUD скрыт" => return "Auto: HUD hidden".into(),
        "Нажмите Tab в матче для считывания перков тиммейтов" => {
            return "Press Tab in a match to scan teammate perks".into();
        }
        "Демо-режим (пример 4 слотов)" => return "Demo mode (4 sample slots)".into(),
        "Список перков очищен" => return "Teammate perks cleared".into(),
        "Остановлено пользователем" => return "Stopped by user".into(),
        "Экстренная остановка" => return "Emergency stop".into(),
        "Завершение работы" => return "Shutting down".into(),
        "Готов — откройте паутину крови в DBD" => return "Ready — open the Bloodweb in DBD".into(),
        "Запуск Авто Бладвеба..." => return "Starting Auto Bloodweb…".into(),
        "Готовлю скан паутины (F9 = СТОП)..." => return "Preparing Bloodweb scan (F9 = STOP)…".into(),
        "Переключаюсь на DBD (1 сек)..." => return "Switching to DBD (1s)…".into(),
        "Обнаружен конец матча" => return "Match end detected".into(),
        "Обнаружено лобби" => return "Lobby detected".into(),
        "Матч завершён (HUD скрыт)" => return "Match ended (HUD hidden)".into(),
        "Обнаружено лобби (Кровавая паутина)" => return "Lobby detected (Bloodweb)".into(),
        "Перепроверяю пакеты Windows OCR..." => return "Re-checking Windows OCR packs…".into(),
        "Сохранение истории матчей приостановлено: исходный файл временно недоступен для чтения" => {
            return "Match history save paused: original file is temporarily unreadable".into();
        }
        "Пауза: окно Dead by Daylight не в фокусе" => return "Paused: Dead by Daylight is not focused".into(),
        "Окно Dead by Daylight не найдено" => return "Dead by Daylight window not found".into(),
        "Остановлено: захват окна игры не возвращает кадры" => return "Stopped: game capture returned no frames".into(),
        "Остановлено: нет подтверждённых доступных узлов" => return "Stopped: no confirmed available nodes".into(),
        "Жду подтверждённые доступные узлы" => return "Waiting for confirmed available nodes".into(),
        "Новый уровень паутины — жду прогрузку всех колец..." => return "New Bloodweb level — waiting for all rings to load…".into(),
        "Остановлено: состояние паутины не стабилизировалось" => return "Stopped: Bloodweb state did not stabilize".into(),
        "Достигнут Престиж (ур. 50) — включите Авто-Престиж для продолжения" => return "Prestige reached (Lv 50) — enable Auto-Prestige to continue".into(),
        "Остановлено: недостаточно Bloodpoints для Престижа (нужно 20 000 BP)" => return "Stopped: not enough Bloodpoints for Prestige (20,000 BP needed)".into(),
        "Остановлено: не удалось подтвердить медальон Престижа" => return "Stopped: could not confirm Prestige medallion".into(),
        "Остановлено: обнаружено движение мыши пользователя" => return "Stopped: user mouse movement detected".into(),
        "Нажимаю OK на окне награды Престижа..." => return "Clicking OK on Prestige reward modal…".into(),
        "Остановлено: Bloodweb не найден на экране" => return "Stopped: Bloodweb not found on screen".into(),
        "Остановлено: не удалось купить узел (закончились Bloodpoints или нет прав администратора)" => return "Stopped: could not purchase node (out of Bloodpoints or missing admin rights)".into(),
        "Остановлено: не удалось подтвердить доступный узел" => return "Stopped: could not confirm available node".into(),
        "Жду свежий кадр с доступным узлом" => return "Waiting for a fresh frame with an available node".into(),
        "Остановлено: повторная проверка паутины не прошла" => return "Stopped: Bloodweb re-check failed".into(),
        "Нажимаю центр (Авто-покупка остатка паутины)..." => return "Clicking center (Auto-buy remaining web)…".into(),
        "Авто-покупка через центр недоступна на этом уровне — докачиваю по узлам..." => return "Center auto-buy unavailable on this level — buying nodes manually…".into(),
        "Центр: Авто-добор паутины" => return "Center: Auto-buy web".into(),
        "Авто-покупка через центр" => return "Center Auto-Buy".into(),
        "Престиж доступен, авто-престиж выключен" => return "Prestige ready, Auto-Prestige is off".into(),
        "Престиж готов (ур. 50 — удерживайте центр)" => return "Prestige ready (Lv 50 — hold center)".into(),
        "Центр Кровавой Паутины не найден (откройте Bloodweb в DBD)" => return "Bloodweb center not found (open Bloodweb in DBD)".into(),
        "Центр найден, жду подтверждённые узлы" => return "Center found, waiting for confirmed nodes".into(),
        "Ивентовый предмет" => return "Event item".into(),
        "Любой перк" => return "Any perk".into(),
        "Пауза" => return "Paused".into(),
        "Остановлено" => return "Stopped".into(),
        "Портрет не найден" => return "Portrait not found".into(),
        "Выбран пользовательский портрет" => return "Using custom portrait".into(),
        "Оптическое стекло готово" => return "Optical glass ready".into(),
        "Ожидание кадра WGC..." => return "Waiting for WGC frame…".into(),
        "Готов (Windows WinRT OCR)" => return "Ready (Windows WinRT OCR)".into(),
        "Готов (Встроенный OCR: RU + EN)" => return "Ready (Built-in OCR: RU + EN)".into(),
        "Загрузка встроенного OCR (RU+EN)…" => return "Downloading built-in OCR (RU+EN)…".into(),
        "Окно DBD не найдено. Запустите игру." => return "DBD window not found. Launch the game.".into(),
        "Ожидаю кадр для распознавания карты…" => return "Waiting for a frame to recognize the map…".into(),
        "Переключитесь в DBD в течение 15 секунд для распознавания карты." => {
            return "Switch to DBD within 15 seconds to recognize the map.".into();
        }
        "Запрос распознавания истёк. Нажмите «Считать сейчас» ещё раз." => {
            return "Recognition request timed out. Click 'Read Now' again.".into();
        }
        "Внимание: не найдены языковые пакеты Windows OCR" => {
            return "Warning: no Windows OCR language packs found".into();
        }
        "Поток распознавания остановлен" => return "OCR worker thread stopped".into(),
        "Не удалось захватить окно DBD для чтения таблицы" => {
            return "Failed to capture DBD window for Tab scoreboard".into();
        }
        "Поток обновления завершился раньше времени." => return "Update thread exited unexpectedly.".into(),
        "Поток отката завершился раньше времени." => return "Rollback thread exited unexpectedly.".into(),
        "Ответ GitHub превышает допустимый размер." => return "GitHub response exceeded size limit.".into(),
        "Тег релиза GitHub должен содержать номер версии, например v4.1.0." => {
            return "GitHub release tag must contain a version number, e.g. v4.1.0.".into();
        }
        "Используйте обычный номер версии без суффикса сборки." => {
            return "Use a plain release version without build metadata.".into();
        }
        "GitHub не опубликовал SHA-256 для архива." => {
            return "GitHub did not publish a SHA-256 digest for the archive.".into();
        }
        "Размер архива обновления недопустим." => return "Update archive size is invalid.".into(),
        "Архив не прошёл проверку размера или SHA-256. Установка отменена." => {
            return "Archive failed size or SHA-256 verification. Install cancelled.".into();
        }
        "Запустите DBDOverlaySuite.exe из распакованной папки Portable." => {
            return "Run DBDOverlaySuite.exe from an extracted Portable folder.".into();
        }
        "Не найдена папка приложения." => return "Application folder not found.".into(),
        "Не найдена папка Windows." => return "Windows folder not found.".into(),
        "Распаковка обновления превысила время ожидания." => return "Update extraction timed out.".into(),
        "ZIP обновления не удалось распаковать. Проверьте архив в релизе." => {
            return "Could not unpack the update ZIP. Check the release archive.".into();
        }
        "Версия или состав Portable-архива не совпадают с релизом." => {
            return "Portable archive version or layout does not match the release.".into();
        }
        "В архиве отсутствует номер сборки." => return "Archive is missing build version metadata.".into(),
        "В архиве отсутствует EXE." => return "Archive is missing DBDOverlaySuite.exe.".into(),
        "Некорректный EXE в архиве обновления." => {
            return "Invalid EXE inside the update archive.".into();
        }
        "Оверлей не закрылся вовремя. Файлы не заменены." => {
            return "Overlay did not close in time. No files were replaced.".into();
        }
        "Оверлей уже запущен. Повторите обновление после его закрытия." => {
            return "Overlay is already running. Retry the update after closing it.".into();
        }
        "Оверлей уже запущен. Повторите откат после его закрытия." => {
            return "Overlay is already running. Retry the rollback after closing it.".into();
        }
        "Предыдущая версия на GitHub не содержит подходящий Portable-архив или SHA-256." => {
            return "The previous GitHub release does not contain a valid Portable archive or SHA-256.".into();
        }
        "Предыдущая версия не завершила запуск вовремя." => {
            return "Previous version did not finish starting in time.".into();
        }
        "Новая версия не завершила запуск вовремя." => {
            return "New version did not finish starting in time.".into();
        }
        "Детектор погони готов" => return "Chase detector ready".into(),
        "Ярлык создан на рабочем столе." => return "Desktop shortcut created.".into(),
        "Ярлык на рабочем столе обновлён." => return "Desktop shortcut updated.".into(),
        "Ярлык удалён с рабочего стола." => return "Desktop shortcut removed.".into(),
        "Папка рабочего стола не найдена." => return "Desktop folder not found.".into(),
        "Папка рабочего стола недоступна." => return "Desktop folder is unavailable.".into(),
        "Ярлык на рабочем столе указывает на другую программу и не был удалён." => {
            return "Desktop shortcut points to another program and was not removed.".into();
        }
        "Создание ярлыка отключено в изолированном тестовом режиме." => {
            return "Shortcut creation is disabled in isolated test mode.".into();
        }
        "Не удалось захватить кадр для скриншота" => {
            return "Failed to capture frame for screenshot".into();
        }
        "Переменная LOCALAPPDATA не определена" => {
            return "LOCALAPPDATA environment variable is not set".into();
        }
        "Файл GameUserSettings.ini не найден (запустите DBD хотя бы один раз)" => {
            return "GameUserSettings.ini not found (launch Dead by Daylight at least once)".into();
        }
        "В GameUserSettings.ini не найдены параметры Dead by Daylight" => {
            return "No Dead by Daylight settings found inside GameUserSettings.ini".into();
        }
        "Перезапуск от администратора" => {
            return "Relaunching as Administrator".into();
        }
        _ => {}
    }

    if let Some(rest) = trimmed.strip_prefix("Не удалось прочитать GameUserSettings.ini: ") {
        return format!("Could not read GameUserSettings.ini: {rest}");
    }

    // Common dynamic prefixes produced by background workers (longest phrases first).
    let replacements: &[(&str, &str)] = &[
        ("Загружено ", "Loaded "),
        (" карт", " maps"),
        (" кэш", " cached"),
        ("Найдено перков: ", "Detected perks: "),
        ("Считано тиммейтов: ", "Matched teammates: "),
        ("Ожидаем портреты HUD (", "Waiting for HUD portraits ("),
        ("Не удалось считать таблицу Tab", "Could not read Tab scoreboard"),
        ("Нет доступа к кликам: запустите через run-admin.bat", "Input blocked: run via run-admin.bat"),
        ("Пауза / Остановлено", "Paused / Stopped"),
        ("Готово! Пройдено уровней: ", "Done! Completed levels: "),
        ("Повышаю Престиж (ур. 50, попытка ", "Prestiging (Lv 50, attempt "),
        ("Жду Кровавую Паутину / анимацию уровня... (", "Waiting for Bloodweb / level animation… ("),
        ("Жду окно награды / новую паутину после Престижа... (", "Waiting for Prestige reward / new Bloodweb… ("),
        ("Остановлено: не удалось проверить покупку. ", "Stopped: could not verify purchase. "),
        ("Остановлено: покупка по маршруту не подтверждена. ", "Stopped: routed purchase not confirmed. "),
        ("Остановлено: недостаточно Bloodpoints", "Stopped: not enough Bloodpoints"),
        ("Остановлено: лимит уровней достигнут", "Stopped: level limit reached"),
        ("Остановлено: центр паутины не найден", "Stopped: Bloodweb center not found"),
        ("Остановлено: нет подтверждённых доступных узлов", "Stopped: no confirmed available nodes"),
        ("Остановлено: покупка не подтверждена", "Stopped: purchase not confirmed"),
        ("Остановлено: ", "Stopped: "),
        ("Повторная попытка покупки: ", "Retrying purchase: "),
        ("Ошибка клика: ", "Click error: "),
        ("Старт через ", "Starting in "),
        ("с — не двигайте мышь (F9 = СТОП)...", "s — don't move mouse (F9 = STOP)…"),
        (" сек...", "s…"),
        ("Ждём окно Dead by Daylight...", "Waiting for Dead by Daylight window…"),
        ("Переключитесь на окно Dead by Daylight...", "Focus Dead by Daylight window…"),
        ("Сканирую паутину...", "Scanning Bloodweb…"),
        ("Покупаю: ", "Buying: "),
        ("Приоритет #", "Priority #"),
        ("Ивент: ", "Event: "),
        ("Ивентовый предмет", "Event item"),
        ("Любой перк", "Any perk"),
        ("Дешёвый узел (", "Cheap node ("),
        ("Филлер: ", "Filler: "),
        ("Филлер (", "Filler ("),
        ("Автопокупка центра...", "Center auto-buy…"),
        ("Престиж (удержание)...", "Prestiging (holding)…"),
        ("Подтверждение награды престижа...", "Confirming prestige reward…"),
        ("Переход на новый уровень...", "Advancing to next level…"),
        ("Автообновление недоступно", "Auto-update unavailable"),
        ("Обновление отложено до сохранения настроек (", "Update deferred until settings save ("),
        ("Откат отложен до сохранения настроек (", "Rollback deferred until settings save ("),
        ("Обновление отложено до сохранения истории матчей (", "Update deferred until match history save ("),
        ("Откат отложен до сохранения истории матчей (", "Rollback deferred until match history save ("),
        ("Обновление отменено. Предыдущая версия восстановлена.", "Update cancelled. Previous version restored."),
        ("Откат отменён. Текущая версия восстановлена.", "Rollback cancelled. Current version restored."),
        ("Предыдущая версия восстановлена, но не запустилась (", "Previous version restored, but failed to launch ("),
        ("Текущая версия восстановлена, но не запустилась (", "Current version restored, but failed to launch ("),
        ("Не удалось проверить релизы GitHub (", "Failed to check GitHub releases ("),
        ("Неверный ответ GitHub (", "Invalid GitHub response ("),
        ("Не удалось скачать предыдущую версию (", "Failed to download previous version ("),
        ("Не удалось скачать обновление (", "Failed to download update ("),
        ("Загрузка прервалась (", "Download interrupted ("),
        ("Не удалось создать папку обновления рядом с приложением (", "Failed to create staging folder next to app ("),
        ("Не удалось запустить распаковку обновления (", "Failed to start archive extraction ("),
        ("Не удалось дождаться распаковки обновления (", "Failed to wait for archive extraction ("),
        ("Не удалось запустить установщик (", "Failed to launch update helper ("),
        ("Не удалось заменить файлы (", "Failed to replace files ("),
        ("Ссылка в папке установки: ", "Symbolic link found in install folder: "),
        ("Не удалось дождаться закрытия оверлея (", "Failed to wait for overlay to close ("),
        ("Не удалось открыть новую версию (", "Failed to launch updated version ("),
        ("Не удалось открыть предыдущую версию (", "Failed to launch previous version ("),
        ("Новая версия завершилась при запуске (", "New version exited during startup ("),
        ("Предыдущая версия завершилась при запуске (", "Previous version exited during startup ("),
        ("Предыдущая версия не завершила запуск вовремя.", "Previous version did not finish starting in time."),
        ("Новая версия не завершила запуск вовремя.", "New version did not finish starting in time."),
        ("Ярлык на рабочем столе обновлён до ", "Desktop shortcut updated to "),
        ("Не удалось определить папку рабочего стола (", "Failed to locate Desktop folder ("),
        ("Не удалось сохранить ярлык на рабочий стол (", "Failed to save desktop shortcut ("),
        ("Не удалось удалить ярлык (", "Failed to remove desktop shortcut ("),
        ("Не удалось обновить файл иконки (", "Failed to update shortcut icon file ("),
        ("Не удалось прочитать ярлык (", "Failed to read desktop shortcut ("),
        ("Не удалось прочитать аргументы ярлыка (", "Failed to read shortcut arguments ("),
        ("Не удалось инициализировать COM (", "Failed to initialize COM ("),
        ("Не удалось определить путь к DBDOverlaySuite.exe", "Failed to locate DBDOverlaySuite.exe"),
        ("Не удалось инициализировать SHA-256.", "Failed to initialize SHA-256."),
        ("Ошибка расчёта SHA-256.", "SHA-256 hashing error."),
        ("Ошибка завершения SHA-256.", "SHA-256 finalize error."),
        ("В релизе ", "Release "),
        (" нет файла ", " is missing asset "),
        ("Ошибка сети: ", "Network error: "),
        ("Ошибка чтения ответа GitHub: ", "Failed to parse GitHub response: "),
        ("Ошибка скачивания: ", "Download error: "),
        ("Ошибка проверки контрольной суммы", "Checksum verification failed"),
        ("Ошибка распаковки архива: ", "Archive unpack error: "),
        ("Нативный D3D11 + DirectComposition активен", "Native D3D11 + DirectComposition active"),
        ("Не удалось инициализировать D3D11", "Failed to initialize D3D11"),
        ("Не удалось изменить видимость в записи", "Failed to change capture visibility"),
        ("Ошибка отрисовки оверлея", "Overlay draw error"),
        ("Ошибка сохранения настроек: ", "Failed to save settings: "),
        ("Готов (WinRT OCR: ", "Ready (WinRT OCR: "),
        ("Готов (WinRT [", "Ready (WinRT ["),
        (" + Встроенный [ru, en])", " + Built-in [ru, en])"),
        ("Загрузка встроенного OCR (RU+EN): ", "Downloading built-in OCR (RU+EN): "),
        ("Ошибка загрузки встроенного OCR: ", "Built-in OCR download failed: "),
        ("OCR (WinRT): ", "OCR (WinRT): "),
        ("OCR: найдена карта ", "OCR: detected map "),
        ("Карта ", "Map "),
        (" · схема среди выбранных авторов пока недоступна", " · callout scheme not available among selected creators"),
        ("У автора ", "Creator "),
        (" нет схемы этой карты", " has no callout scheme for this map"),
        ("текст не распознан", "no text recognized"),
        ("Индекс карт обновлён", "Map index updated"),
        ("Индекс схем обновлён", "Map index updated"),
        ("Индекс схем не обновился: ", "Map index refresh failed: "),
        ("Обновлено: ", "Updated: "),
        (" схем, ", " schemes, "),
        (" авторов", " creators"),
        ("Загружаю схему: ", "Loading scheme: "),
        ("Загружена карта: ", "Loaded map: "),
        ("Карта из кэша: ", "Cached map: "),
        (" · свежая схема пока недоступна", " · latest scheme unavailable"),
        ("Ошибка загрузки карты: ", "Map download error: "),
        ("Скачивание отменено", "Download cancelled"),
        ("Загрузка завершена", "Download complete"),
        ("Готово! Скачано: ", "Done! Downloaded: "),
        ("Ошибок: ", "Errors: "),
        ("Портрет: ", "Portrait: "),
        ("Пакет Competitive", "Competitive pack"),
        ("Пакет Classic", "Classic pack"),
        ("Узлов ", "Nodes "),
        ("Доступно ", "Available "),
        ("Опознано ", "Matched "),
        ("Скриншот сохранён: ", "Screenshot saved: "),
        ("Не удалось создать папку скриншотов: ", "Failed to create screenshots folder: "),
        ("Ошибка сохранения PNG: ", "Failed to save PNG: "),
        ("Папка не найдена: ", "Folder not found: "),
        ("Не удалось открыть Проводник: ", "Failed to open Explorer: "),
    ];

    let mut out = msg.to_string();
    for &(ru, en) in replacements {
        if out.contains(ru) {
            out = out.replace(ru, en);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_hotkeys_and_accents_have_english_and_russian_labels() {
        for &(id, ru, _) in crate::config::HOTKEY_LIST {
            assert!(!ru.is_empty());
            let en = hotkey_title(id, UiLang::En);
            assert!(!en.is_empty(), "Missing EN hotkey label for {id}");
            assert_ne!(en, ru, "EN hotkey label should differ from RU for {id}");
        }
        for idx in 0..crate::onevone::PALETTE.len() {
            assert!(!accent_name(idx, UiLang::Ru).is_empty());
            assert!(!accent_name(idx, UiLang::En).is_empty());
        }
    }

    #[test]
    fn character_name_formats_per_language_without_losing_canonical_key() {
        assert_eq!(format_character_name("The Blight (Мор)", UiLang::Ru), "The Blight (Мор)");
        assert_eq!(format_character_name("The Blight (Мор)", UiLang::En), "The Blight");
        assert_eq!(format_character_name("Custom Name", UiLang::En), "Custom Name");
    }

    #[test]
    fn bloodweb_statuses_and_reasons_translate_cleanly_to_english() {
        let samples = [
            "Готов — откройте паутину крови в DBD",
            "Переключаюсь на DBD (1 сек)...",
            "Старт через 1с — не двигайте мышь (F9 = СТОП)...",
            "Пауза: окно Dead by Daylight не в фокусе",
            "Окно Dead by Daylight не найдено",
            "Остановлено: захват окна игры не возвращает кадры",
            "Остановлено: нет подтверждённых доступных узлов",
            "Жду подтверждённые доступные узлы",
            "Новый уровень паутины — жду прогрузку всех колец...",
            "Остановлено: состояние паутины не стабилизировалось",
            "Достигнут Престиж (ур. 50) — включите Авто-Престиж для продолжения",
            "Остановлено: недостаточно Bloodpoints для Престижа (нужно 20 000 BP)",
            "Остановлено: не удалось подтвердить медальон Престижа",
            "Повышаю Престиж (ур. 50, попытка 2)...",
            "Остановлено: обнаружено движение мыши пользователя",
            "Нажимаю OK на окне награды Престижа...",
            "Жду Кровавую Паутину / анимацию уровня... (4)",
            "Жду окно награды / новую паутину после Престижа... (12)",
            "Остановлено: Bloodweb не найден на экране",
            "Остановлено: не удалось купить узел (закончились Bloodpoints или нет прав администратора)",
            "Остановлено: не удалось подтвердить доступный узел",
            "Жду свежий кадр с доступным узлом",
            "Покупаю: Приоритет #1: Brand New Part (620,327)",
            "Покупаю: Ивент: Escape! Cake (500,400)",
            "Покупаю: Ивентовый предмет (500,400)",
            "Покупаю: Любой перк (500,400)",
            "Покупаю: Дешёвый узел (brown) (500,400)",
            "Покупаю: Филлер: Bandages (500,400)",
            "Покупаю: Филлер (green) (500,400)",
            "Повторная попытка покупки: Приоритет #2: Styptic Agent",
            "Остановлено: покупка по маршруту не подтверждена. Любой перк",
            "Остановлено: не удалось проверить покупку. Ивентовый предмет",
            "Остановлено: повторная проверка паутины не прошла",
            "Нажимаю центр (Авто-покупка остатка паутины)...",
            "Авто-покупка через центр недоступна на этом уровне — докачиваю по узлам...",
            "Центр: Авто-добор паутины",
            "Авто-покупка через центр",
            "Престиж доступен, авто-престиж выключен",
            "Престиж готов (ур. 50 — удерживайте центр)",
            "Центр Кровавой Паутины не найден (откройте Bloodweb в DBD)",
            "Центр найден, жду подтверждённые узлы",
            "Готово! Пройдено уровней: 5",
            "Пауза / Остановлено (F8)",
            "Экстренная остановка",
            "Ошибка клика: SendInput failed",
            "Завершение работы",
        ];
        for msg in samples {
            let en = localize_status(msg, UiLang::En);
            assert_ne!(en, msg, "expected English translation for: {msg}");
            assert!(
                !en.chars().any(|c| matches!(c, 'А'..='я' | 'Ё' | 'ё')),
                "Cyrillic leaked into EN status for '{msg}' -> '{en}'"
            );
            // Russian stays untouched
            assert_eq!(localize_status(msg, UiLang::Ru), msg);
        }
    }

    #[test]
    fn localize_status_translates_updater_ocr_and_worker_messages_to_english() {
        for (ru, expected_en_sub) in [
            ("Готов (Windows WinRT OCR)", "Ready (Windows WinRT OCR)"),
            ("Готов (WinRT OCR: ru-RU, en-US)", "Ready (WinRT OCR: ru-RU, en-US)"),
            ("Готов (WinRT [ru-RU] + Встроенный [ru, en])", "Ready (WinRT [ru-RU] + Built-in [ru, en])"),
            ("Обнаружено лобби", "Lobby detected"),
            ("Перепроверяю пакеты Windows OCR...", "Re-checking Windows OCR packs…"),
            ("Не удалось проверить релизы GitHub (timeout).", "Failed to check GitHub releases (timeout)."),
            ("Архив не прошёл проверку размера или SHA-256. Установка отменена.", "SHA-256 verification"),
            ("Распаковка обновления превысила время ожидания.", "timed out"),
            ("Карта Midwich · схема среди выбранных авторов пока недоступна", "callout scheme not available"),
            ("Не удалось захватить окно DBD для чтения таблицы", "Tab scoreboard"),
            ("Ярлык создан на рабочем столе.", "Desktop shortcut created."),
            ("Ярлык на рабочем столе обновлён до v4.9.5.", "Desktop shortcut updated to v4.9.5."),
            ("Ярлык удалён с рабочего стола.", "Desktop shortcut removed."),
            ("Не удалось сохранить ярлык на рабочий стол (denied).", "Failed to save desktop shortcut (denied)."),
            ("Откат отменён. Текущая версия восстановлена.", "Rollback cancelled. Current version restored."),
            ("Откат отменён. Текущая версия восстановлена. Не удалось заменить файлы (Ссылка в папке установки: assets).", "Rollback cancelled. Current version restored. Failed to replace files (Symbolic link found in install folder: assets)."),
            ("Откат отменён. Текущая версия восстановлена. Предыдущая версия не завершила запуск вовремя.", "Rollback cancelled. Current version restored. Previous version did not finish starting in time."),
            ("Откат отложен до сохранения настроек (denied).", "Rollback deferred until settings save (denied)."),
            ("Поток отката завершился раньше времени.", "Rollback thread exited unexpectedly."),
            ("Не удалось скачать предыдущую версию (timeout).", "Failed to download previous version (timeout)."),
            ("GitHub не опубликовал SHA-256 для архива.", "GitHub did not publish a SHA-256 digest for the archive."),
            ("ZIP обновления не удалось распаковать. Проверьте архив в релизе.", "Could not unpack the update ZIP. Check the release archive."),
            ("Некорректный EXE в архиве обновления.", "Invalid EXE inside the update archive."),
            ("Не удалось запустить установщик (access denied).", "Failed to launch update helper (access denied)."),
            ("Оверлей уже запущен. Повторите откат после его закрытия.", "Overlay is already running. Retry the rollback after closing it."),
            ("Предыдущая версия на GitHub не содержит подходящий Portable-архив или SHA-256.", "The previous GitHub release does not contain a valid Portable archive or SHA-256."),
            ("Не удалось открыть предыдущую версию (err).", "Failed to launch previous version (err)."),
            ("Предыдущая версия завершилась при запуске (1).", "Previous version exited during startup (1)."),
            ("Текущая версия восстановлена, но не запустилась (err).", "Current version restored, but failed to launch (err)."),
        ] {
            let en = localize_status(ru, UiLang::En);
            assert!(
                en.contains(expected_en_sub),
                "expected '{expected_en_sub}' in localized status for '{ru}', got '{en}'"
            );
            assert!(
                !en.chars().any(|c| matches!(c, 'А'..='я' | 'Ё' | 'ё')),
                "Cyrillic leaked into EN status for '{ru}' -> '{en}'"
            );
            assert_eq!(localize_status(ru, UiLang::Ru), ru);
        }
    }
}
