use super::*;

pub(in crate::ui) const TOPBAR_SEARCH_INPUT_ID: &str = "topbar_feature_search_input";

pub(in crate::ui) fn surrender_topbar_search_focus(ctx: &egui::Context) {
    ctx.memory_mut(|m| m.surrender_focus(egui::Id::new(TOPBAR_SEARCH_INPUT_ID)));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum FeatureTarget {
    Navigate {
        tab: Tab,
        section: Option<&'static str>,
    },
    OpenResetPositions,
    ToggleHudEditor,
    ToggleMoveHud,
    ToggleObsHide,
    ToggleDbdOnly,
    ToggleLang,
    ApplyProfile(ModeProfileId),
    StartTutorial,
}

#[derive(Debug, Clone, Copy)]
pub(in crate::ui) struct FeatureEntry {
    pub(in crate::ui) id: &'static str,
    pub(in crate::ui) title_ru: &'static str,
    pub(in crate::ui) title_en: &'static str,
    pub(in crate::ui) subtitle_ru: &'static str,
    pub(in crate::ui) subtitle_en: &'static str,
    pub(in crate::ui) category_ru: &'static str,
    pub(in crate::ui) category_en: &'static str,
    pub(in crate::ui) keywords: &'static str,
    pub(in crate::ui) icon: NavIcon,
    pub(in crate::ui) target: FeatureTarget,
    pub(in crate::ui) quick_access: bool,
}

impl FeatureEntry {
    #[inline]
    pub(in crate::ui) fn title(&self, lang: UiLang) -> &'static str {
        lang.t(self.title_ru, self.title_en)
    }

    #[inline]
    pub(in crate::ui) fn subtitle(&self, lang: UiLang) -> &'static str {
        lang.t(self.subtitle_ru, self.subtitle_en)
    }

    #[inline]
    pub(in crate::ui) fn category(&self, lang: UiLang) -> &'static str {
        lang.t(self.category_ru, self.category_en)
    }
}

pub(in crate::ui) const FEATURE_CATALOG: &[FeatureEntry] = &[
    // ── Quick Actions & Overlay Layout ──
    FeatureEntry {
        id: "reset_positions",
        title_ru: "Сбросить позиции оверлеев",
        title_en: "Reset Overlay Positions",
        subtitle_ru: "Вернуть один или все оверлеи в стандартное расположение",
        subtitle_en: "Restore one or all overlays to their default screen locations",
        category_ru: "Действие",
        category_en: "Action",
        keywords: "сброс позиций сбросить позиции вернуть позиции по умолчанию уехал пропал оверлей reset positions default layout restore overlay",
        icon: NavIcon::Settings,
        target: FeatureTarget::OpenResetPositions,
        quick_access: true,
    },
    FeatureEntry {
        id: "hud_editor",
        title_ru: "Редактор HUD (все оверлеи)",
        title_en: "HUD Editor (All Overlays)",
        subtitle_ru: "Показать все оверлеи сразу, двигать ЛКМ с привязкой и вкл/выкл ПКМ",
        subtitle_en: "Preview all overlays at once, drag with smart guides, RMB toggles ON/OFF",
        category_ru: "Действие",
        category_en: "Action",
        keywords: "редактор худ расставить двигать переместить макет оверлеи выравнивание layout studio hud editor arrange drag snap",
        icon: NavIcon::Map,
        target: FeatureTarget::ToggleHudEditor,
        quick_access: true,
    },
    FeatureEntry {
        id: "move_hud",
        title_ru: "Позиции (перемещение активных)",
        title_en: "Move HUD (Drag Active Overlays)",
        subtitle_ru: "Разблокировать активные оверлеи поверх игры с автовыравниванием",
        subtitle_en: "Unlock active overlays over DBD with smart alignment guides",
        category_ru: "Действие",
        category_en: "Action",
        keywords: "позиции двигать перетащить разблокировать редактировать оверлеи move hud edit mode drag unlock",
        icon: NavIcon::Map,
        target: FeatureTarget::ToggleMoveHud,
        quick_access: true,
    },
    FeatureEntry {
        id: "obs_hide",
        title_ru: "Скрыть оверлеи от OBS / Discord",
        title_en: "Hide Overlays from OBS / Discord",
        subtitle_ru: "Переключить защиту оверлеев от захвата экрана и стримов",
        subtitle_en: "Toggle excluding overlay windows from screen capture and streams",
        category_ru: "Действие",
        category_en: "Action",
        keywords: "обс дискорд стрим запись захват скрыть obs discord stream capture exclude privacy",
        icon: NavIcon::Shield,
        target: FeatureTarget::ToggleObsHide,
        quick_access: false,
    },
    FeatureEntry {
        id: "dbd_only",
        title_ru: "Показывать только в DBD",
        title_en: "Show Only When DBD Is Focused",
        subtitle_ru: "Автоматически скрывать оверлеи, когда окно DBD не активно",
        subtitle_en: "Automatically hide overlays whenever Dead by Daylight is not focused",
        category_ru: "Действие",
        category_en: "Action",
        keywords: "только дбд фокус скрывать вне игры dbd only focus active window auto hide",
        icon: NavIcon::Activity,
        target: FeatureTarget::ToggleDbdOnly,
        quick_access: false,
    },
    FeatureEntry {
        id: "toggle_lang",
        title_ru: "Переключить язык (RU / EN)",
        title_en: "Switch Language (RU / EN)",
        subtitle_ru: "Мгновенная смена языка меню и всех оверлеев",
        subtitle_en: "Switch menu and overlay language between Russian and English",
        category_ru: "Действие",
        category_en: "Action",
        keywords: "язык русский английский перевод language russian english ru en",
        icon: NavIcon::Settings,
        target: FeatureTarget::ToggleLang,
        quick_access: false,
    },
    FeatureEntry {
        id: "profile_surv",
        title_ru: "Профиль: Паблик Сурв",
        title_en: "Profile: Public Survivor",
        subtitle_ru: "Карта, Перки тиммейтов, DS (60с), Pablo и трекер Порч",
        subtitle_en: "Map, Teammate Perks, DS (60s), Pablo chase timer & Hex tracker",
        category_ru: "Профиль",
        category_en: "Profile",
        keywords: "профиль сурв выживший паблик режим пресет profile survivor public preset",
        icon: NavIcon::People,
        target: FeatureTarget::ApplyProfile(ModeProfileId::PublicSurvivor),
        quick_access: false,
    },
    FeatureEntry {
        id: "profile_killer",
        title_ru: "Профиль: Паблик Киллер",
        title_en: "Profile: Public Killer",
        subtitle_ru: "Карта, DS (60с), Винстрик и Прицел без лишних окон",
        subtitle_en: "Map, DS (60s), Winstreak & Crosshair without survivor clutter",
        category_ru: "Профиль",
        category_en: "Profile",
        keywords: "профиль киллер ман маньяк убийца паблик режим пресет profile killer public preset",
        icon: NavIcon::Flame,
        target: FeatureTarget::ApplyProfile(ModeProfileId::PublicKiller),
        quick_access: false,
    },
    FeatureEntry {
        id: "profile_1v1",
        title_ru: "Профиль: 1v1",
        title_en: "Profile: 1v1",
        subtitle_ru: "1v1-таймер и карта коллаутов без паблик-оверлеев",
        subtitle_en: "1v1 duel timer & Map callouts without public match overlays",
        category_ru: "Профиль",
        category_en: "Profile",
        keywords: "профиль 1v1 1на1 дуэль таймер режим profile duel timer",
        icon: NavIcon::Timer,
        target: FeatureTarget::ApplyProfile(ModeProfileId::OneVOne),
        quick_access: false,
    },
    FeatureEntry {
        id: "tutorial",
        title_ru: "Обучение по оверлею",
        title_en: "Overlay Tutorial",
        subtitle_ru: "Интерактивный тур по профилям, редактору HUD и модулям",
        subtitle_en: "Interactive guided tour of profiles, HUD editor, and modules",
        category_ru: "Действие",
        category_en: "Action",
        keywords: "обучение гайд помощь инструкция первый запуск тур tutorial guide help onboarding",
        icon: NavIcon::Activity,
        target: FeatureTarget::StartTutorial,
        quick_access: false,
    },
    // ── Modules & Pages ──
    FeatureEntry {
        id: "bloodweb",
        title_ru: "Auto Bloodweb (Авто-паутина)",
        title_en: "Auto Bloodweb",
        subtitle_ru: "Автопрокачка Кровавой Паутины, очередь приоритетов и дешёвый престиж",
        subtitle_en: "Auto-level Bloodweb, priority queue, and cheap prestige",
        category_ru: "Автоматизация",
        category_en: "Automation",
        keywords: "бладвеб паутина автопаутина бв бп очки крови приоритеты аддоны предметы подношения престиж автокликер bloodweb bw addons items offerings cheap prestige queue",
        icon: NavIcon::Network,
        target: FeatureTarget::Navigate { tab: Tab::Bloodweb, section: None },
        quick_access: true,
    },
    FeatureEntry {
        id: "pablo_chase",
        title_ru: "Pablo — Таймер погони",
        title_en: "Pablo — Chase Timer",
        subtitle_ru: "Авто-таймер погони, разбивка до и после первого хита и история",
        subtitle_en: "Auto chase timer with time-to-first-hit breakdown and history",
        category_ru: "Автоматизация",
        category_en: "Automation",
        keywords: "пабло погоня чейз таймер хит автостарт история pablo chase timer first hit",
        icon: NavIcon::Activity,
        target: FeatureTarget::Navigate { tab: Tab::Pablo, section: Some("pablo_chase") },
        quick_access: false,
    },
    FeatureEntry {
        id: "pablo_hex",
        title_ru: "Трекер раскрытых порч (Hex)",
        title_en: "Revealed Hex Tracker",
        subtitle_ru: "Автоматический список порч на всех языках и выбор шрифта",
        subtitle_en: "Tracks revealed Hex perks across all languages with custom font",
        category_ru: "Pablo",
        category_en: "Pablo",
        keywords: "порчи порча хекс проклятие тотем руин шрифт порч ocr распознавание hex cursed totem ruin plaything pablo",
        icon: NavIcon::Activity,
        target: FeatureTarget::Navigate { tab: Tab::Pablo, section: Some("pablo_hex") },
        quick_access: false,
    },
    FeatureEntry {
        id: "map_display",
        title_ru: "Карта и коллауты (Прозрачный / Оригинал)",
        title_en: "Map & Callouts (Transparent / Original)",
        subtitle_ru: "Автодетект карты через OCR, прозрачный вырез, поворот, угол и масштаб",
        subtitle_en: "OCR map auto-detection, transparent cutout, rotation, corner, and scale",
        category_ru: "Автоматизация",
        category_en: "Automation",
        keywords: "карта коллауты схемы мапа прозрачный вырез оригинал ocr автодетект поворот угол эндгейм map callouts transparent original cutout rotation corner endgame tab",
        icon: NavIcon::Map,
        target: FeatureTarget::Navigate { tab: Tab::Map, section: Some("map_display") },
        quick_access: true,
    },
    FeatureEntry {
        id: "map_creators",
        title_ru: "Авторы схем, кэш и своя папка карт",
        title_en: "Map Creators, Cache & Custom Folder",
        subtitle_ru: "Hens333, LucaFontanot, оффлайн-кэш и импорт локальной папки коллаутов",
        subtitle_en: "Hens333, LucaFontanot, offline cache, and local custom callout folder import",
        category_ru: "Карта",
        category_en: "Map",
        keywords: "авторы карт hens333 lucafontanot кэш скачать карты оффлайн своя папка локальная импорт custom folder local import creators cache download offline",
        icon: NavIcon::Map,
        target: FeatureTarget::Navigate { tab: Tab::Map, section: Some("map_creators") },
        quick_access: false,
    },
    FeatureEntry {
        id: "ds",
        title_ru: "Decisive Strike (DS / Осколок)",
        title_en: "Decisive Strike (DS)",
        subtitle_ru: "Таймер 60с после снятия с крюка, автодетект, ромб перка / капсулы",
        subtitle_en: "60s unhook countdown, HUD auto-detect, perk diamond / capsules",
        category_ru: "Игровые модули",
        category_en: "Game Modules",
        keywords: "дс осколок решающий удар крюк снятие туннель таймер слоты ромб капсулы ds decisive strike unhook diamond capsules",
        icon: NavIcon::Shield,
        target: FeatureTarget::Navigate { tab: Tab::Ds, section: None },
        quick_access: true,
    },
    FeatureEntry {
        id: "teammate_perks",
        title_ru: "Перки тиммейтов (Tab)",
        title_en: "Teammate Perks (Tab)",
        subtitle_ru: "Считывание перков из таблицы Tab, компактная раскладка 2×2",
        subtitle_en: "Reads perks from Tab scoreboard in a 2×2 diamond layout",
        category_ru: "Игровые модули",
        category_en: "Game Modules",
        keywords: "перки тиммейты союзники таб таблица ромб 2x2 иконки портреты teammate perks tab scoreboard diamond",
        icon: NavIcon::People,
        target: FeatureTarget::Navigate { tab: Tab::TeammatePerks, section: None },
        quick_access: false,
    },
    FeatureEntry {
        id: "swf_room",
        title_ru: "SWF Пати — Комната и синхронизация",
        title_en: "SWF Party — Room & Sync",
        subtitle_ru: "Комната по коду, синхронизация карты, порч, перков и эконом-режим",
        subtitle_en: "6-char room code, sync Map, Hexes, Perks, Chases, and Economy Mode",
        category_ru: "Игровые модули",
        category_en: "Game Modules",
        keywords: "свф пати друзья комната код синк эконом релей lan radmin swf party room sync friends economy relay",
        icon: NavIcon::Party,
        target: FeatureTarget::Navigate { tab: Tab::Swf, section: Some("swf_room") },
        quick_access: false,
    },
    FeatureEntry {
        id: "swf_overlay",
        title_ru: "SWF Мини-оверлей пати",
        title_en: "SWF Party Mini-Overlay",
        subtitle_ru: "Компактная плашка пати и погонь тиммейтов, масштаб и прозрачность",
        subtitle_en: "Compact party status & teammate chase pill, scale, opacity, and position",
        category_ru: "SWF Пати",
        category_en: "SWF Party",
        keywords: "мини оверлей пати плашка погони друзей swf overlay party pill chase",
        icon: NavIcon::Party,
        target: FeatureTarget::Navigate { tab: Tab::Swf, section: Some("swf_overlay") },
        quick_access: false,
    },
    FeatureEntry {
        id: "timer_1v1",
        title_ru: "1v1 Таймер погони (7 тем OverlayTools)",
        title_en: "1v1 Chase Timer (7 OverlayTools Themes)",
        subtitle_ru: "7 тем (Minimal Glass, Circular, Arcade, Nano, Slate), 28 градиентов, +/- счёт, история",
        subtitle_en: "7 themes (Minimal Glass, Circular, Arcade, Nano, Slate), 28 accents, +/- score, history",
        category_ru: "Игровые модули",
        category_en: "Game Modules",
        keywords: "1v1 1на1 дуэль таймер счёт раунд пауза своп миллисекунды очки minimal glass circular nostalgia arcade nano strip slate stack gradient rainbow pride history timer duel score arm swap accent",
        icon: NavIcon::Timer,
        target: FeatureTarget::Navigate { tab: Tab::Timer1v1, section: None },
        quick_access: false,
    },
    FeatureEntry {
        id: "streak",
        title_ru: "Винстрик (All-Killers 45 / Copycat / Скриншоты)",
        title_en: "Winstreak (All-Killers 45 / Copycat / Screenshots)",
        subtitle_ru: "7 тем OverlayTools, 45 WR, цикл после +1, режим Все киллеры (X/45) и скриншот итогов",
        subtitle_en: "7 OverlayTools themes, 45 WRs, cycle after +1, All-Killers (X/45), and scoreboard screenshots",
        category_ru: "Винстрик и прицел",
        category_en: "Streak & Crosshair",
        keywords: "винстрик стрик серия побед все киллеры 45 copycat скриншот таблица цикл steaxs chevron monolith nano glass editorial world record wr pb winstreak streak all killers portrait screenshot cycle",
        icon: NavIcon::Flame,
        target: FeatureTarget::Navigate { tab: Tab::StreakCrosshair, section: Some("streak") },
        quick_access: false,
    },
    FeatureEntry {
        id: "crosshair",
        title_ru: "Прицел (Пресет-код и режим удержания)",
        title_en: "Center Crosshair (Preset Code & Hold Mode)",
        subtitle_ru: "Форма, размер, обводка, код пресета для обмена и режим переключения / удержания",
        subtitle_en: "Shape, size, outline, shareable preset code, and Toggle / Hold hotkey mode",
        category_ru: "Винстрик и прицел",
        category_en: "Streak & Crosshair",
        keywords: "прицел перекрестие точка кольцо шеврон охотница хантресс стрелок обводка код пресет удержание mouse4 mouse5 crosshair dot ring chevron huntress deathslinger preset code hold toggle",
        icon: NavIcon::Flame,
        target: FeatureTarget::Navigate { tab: Tab::StreakCrosshair, section: Some("crosshair") },
        quick_access: false,
    },
    // ── Settings Sections ──
    FeatureEntry {
        id: "appearance",
        title_ru: "Оформление, тема и масштаб окна",
        title_en: "Theme, Language & Interface Scale",
        subtitle_ru: "Google UI / Liquid Glass / Тихий Графит / OverlayTools, масштаб окна (90–150%)",
        subtitle_en: "Google UI / Liquid Glass / Quiet Graphite / OverlayTools, window scale (90–150%)",
        category_ru: "Настройки",
        category_en: "Settings",
        keywords: "оформление тема стекло гугл тихий графит overlaytools dbdoverlaytools без рамок liquid glass google ui quiet graphite frameless масштаб окна зум оптика размытие d3d11 appearance theme scale dpi zoom optical blur",
        icon: NavIcon::Settings,
        target: FeatureTarget::Navigate { tab: Tab::Settings, section: Some("appearance") },
        quick_access: false,
    },
    FeatureEntry {
        id: "diagnostics",
        title_ru: "Диагностика и автовосстановление оверлея",
        title_en: "Overlay Diagnostics & Auto-Repair",
        subtitle_ru: "Проверка FSO, DirectComposition, позиций (720p/1080p), тестовый баннер, режим совместимости и отчёт",
        subtitle_en: "Checks Windows FSO, DirectComposition, off-screen positions, test banner, compatibility mode & support report",
        category_ru: "Настройки",
        category_en: "Settings",
        keywords: "диагностика ремонт восстановление пропал оверлей не виден 720p 1280 fullscreen fso оптимизация отчёт скопировать режим совместимости слои перезапуск тест diagnostics repair missing overlay invisible report copy compat layered restart test",
        icon: NavIcon::Shield,
        target: FeatureTarget::Navigate { tab: Tab::Settings, section: Some("diagnostics") },
        quick_access: true,
    },
    FeatureEntry {
        id: "obs_capture",
        title_ru: "Совместимость захвата OBS и конфиг DBD",
        title_en: "Capture Compatibility (OBS) & DBD Config",
        subtitle_ru: "3 режима совместимости OBS (DComp / Window Capture / Max) и открытие WindowsClient",
        subtitle_en: "3-way OBS capture compatibility (DComp / Window Capture / Max) and open DBD config folder",
        category_ru: "Настройки",
        category_en: "Settings",
        keywords: "обс захват окна видимость конфиг папка gameusersettings windowsclient obs capture window visibility dcomp toolwindow dbd config folder borderless",
        icon: NavIcon::Settings,
        target: FeatureTarget::Navigate { tab: Tab::Settings, section: Some("obs_capture") },
        quick_access: false,
    },
    FeatureEntry {
        id: "dbd_scale_general",
        title_ru: "Автокалибровка из DBD, масштаб HUD / UI и общие",
        title_en: "DBD Auto-Calibration, HUD / UI Scale & General",
        subtitle_ru: "Синхронизация GameUserSettings.ini, проценты HUD/UI (70–105%), рекомендации, диагностика",
        subtitle_en: "Sync GameUserSettings.ini, in-game HUD/UI percentages (70–105%), recommendations, diagnostics",
        category_ru: "Настройки",
        category_en: "Settings",
        keywords: "автокалибровка синхронизация gameusersettings ini масштаб hud масштаб ui худ дбд рекомендации squarefont шрифт диагностика журнал общие решейд полноэкранный auto calibrate sync reshade dxgi fullscreen hud scale ui scale recommendations diag log general",
        icon: NavIcon::Settings,
        target: FeatureTarget::Navigate { tab: Tab::Settings, section: Some("dbd_scale") },
        quick_access: false,
    },
    FeatureEntry {
        id: "desktop_shortcut",
        title_ru: "Ярлык на рабочем столе",
        title_en: "Desktop Shortcut",
        subtitle_ru: "Создать, обновить или удалить ярлык DBD Overlay Suite",
        subtitle_en: "Create, refresh, or remove the desktop shortcut",
        category_ru: "Настройки",
        category_en: "Settings",
        keywords: "ярлык рабочий стол запуск иконка desktop shortcut lnk",
        icon: NavIcon::Settings,
        target: FeatureTarget::Navigate { tab: Tab::Settings, section: Some("general") },
        quick_access: false,
    },
    FeatureEntry {
        id: "resolution",
        title_ru: "Разрешение игры, 4:3 и полосы",
        title_en: "Game Resolution, 4:3 & Black Bars",
        subtitle_ru: "Растянутое разрешение (1440×1080, 4:3, 5:4), 16:10 и ручная обрезка",
        subtitle_en: "Stretched resolution (1440×1080, 4:3, 5:4), 16:10, and custom crop",
        category_ru: "Настройки",
        category_en: "Settings",
        keywords: "разрешение 4:3 5:4 16:10 21:9 растянутое полосы чёрные полосы обрезка кроп 1440 1920 решейд полноэкранный resolution stretched viewport bars aspect crop reshade fullscreen",
        icon: NavIcon::Settings,
        target: FeatureTarget::Navigate { tab: Tab::Settings, section: Some("resolution") },
        quick_access: true,
    },
    FeatureEntry {
        id: "hotkeys",
        title_ru: "Горячие клавиши (Бинды)",
        title_en: "Hotkeys & Keybinds",
        subtitle_ru: "Настройка и сброс всех клавиш управления оверлеями",
        subtitle_en: "Customize and reset all overlay keybinds",
        category_ru: "Настройки",
        category_en: "Settings",
        keywords: "горячие клавиши бинды клавиши хоткеи кнопки f5 f8 f9 ctrl hotkeys keybinds binds shortcuts",
        icon: NavIcon::Settings,
        target: FeatureTarget::Navigate { tab: Tab::Settings, section: Some("hotkeys") },
        quick_access: true,
    },
    FeatureEntry {
        id: "updates",
        title_ru: "Обновления и откат версии",
        title_en: "Updates & Version Rollback",
        subtitle_ru: "Проверка релизов GitHub и откат на предыдущую стабильную версию",
        subtitle_en: "Check GitHub releases and roll back to the previous stable version",
        category_ru: "Настройки",
        category_en: "Settings",
        keywords: "обновления апдейт версия откат github скачать updates update version rollback downgrade",
        icon: NavIcon::Settings,
        target: FeatureTarget::Navigate { tab: Tab::Settings, section: Some("updates") },
        quick_access: false,
    },
    // ── OverlayTools v2.0 Wave 2 Exclusive Overlays ──
    FeatureEntry {
        id: "ot_event_timers",
        title_ru: "Таймеры событий (14 DBD + свои 1с–1ч)",
        title_en: "Event Timers (14 Built-in + Custom 1s–1h)",
        subtitle_ru: "11 ромбов перков, полосы Hook Stage и Ярость Они (+6/+8/+10с), Wiggle и свои отсчёты",
        subtitle_en: "11 perk/power diamonds, Hook Stage & Oni Blood Fury (+6/+8/+10s) bars, Wiggle medallion, custom 1s–1h",
        category_ru: "Таймеры и колёса",
        category_en: "Timers & Wheels",
        keywords: "таймеры событий bt ds otr mft wglf corrupt dragon grip dms bamboozle reassurance victor hook stage oni blood fury wiggle custom countdown event timers diamonds",
        icon: NavIcon::Timer,
        target: FeatureTarget::Navigate { tab: Tab::EventTimers, section: None },
        quick_access: false,
    },
    FeatureEntry {
        id: "ot_spin_wheels",
        title_ru: "Колёса персонажей (45 киллеров / 55 сурвов)",
        title_en: "Killer & Survivor Spin Wheels (45 / 55)",
        subtitle_ru: "Анимированное колесо, 1v1 пресет из 12 киллеров, исключения, без повторов и история",
        subtitle_en: "Animated portrait wheel, 1v1 12-killer preset, exclusions, no-repeats, All-Killers sync & history",
        category_ru: "Таймеры и колёса",
        category_en: "Timers & Wheels",
        keywords: "колесо рулетка рандом киллер сурв выживший 45 55 1v1 пресет spin wheel roulette random killer survivor preset pool",
        icon: NavIcon::Flame,
        target: FeatureTarget::Navigate { tab: Tab::SpinWheels, section: None },
        quick_access: false,
    },
    FeatureEntry {
        id: "ot_win_loss",
        title_ru: "Счётчик Win / Loss (4 стиля)",
        title_en: "Win / Loss Counter (4 Styles)",
        subtitle_ru: "Счёт побед/поражений за сессию и винрейт в 4 стилях (Neon Pill, Glass Split, Bar, Minimal)",
        subtitle_en: "Session wins, losses & winrate across 4 styles (Neon Pill, Glass Split, Esports Bar, Minimal)",
        category_ru: "Турниры и стрим",
        category_en: "Competitive",
        keywords: "вин лосс счетчик побед поражений винрейт win loss counter session winrate neon pill",
        icon: NavIcon::Activity,
        target: FeatureTarget::Navigate { tab: Tab::WinLoss, section: None },
        quick_access: false,
    },
    FeatureEntry {
        id: "ot_scoreboard",
        title_ru: "Табло матча (Scoreboard · 3 стиля)",
        title_en: "Match Scoreboard (3 Styles)",
        subtitle_ru: "Компактное табло счёта 1v1 / лиги (Default Blue, White Plates, Long Names)",
        subtitle_en: "Competitive 1v1 / ranked scoreboard (Default Blue, White Name Plates, Long Names)",
        category_ru: "Турниры и стрим",
        category_en: "Competitive",
        keywords: "табло счет матч бо5 bo5 scoreboard dbdranked match score",
        icon: NavIcon::Activity,
        target: FeatureTarget::Navigate { tab: Tab::Scoreboard, section: None },
        quick_access: false,
    },
    FeatureEntry {
        id: "ot_scrims",
        title_ru: "Скримы (Scrims · 5 тем)",
        title_en: "Scrims Overlay (5 Themes)",
        subtitle_ru: "Карточка скрима с портретом персонажа, стороной, оппонентом и регламентом",
        subtitle_en: "Scrim card with character portrait, Killer/Survivor side, opponent & ruleset badge",
        category_ru: "Турниры и стрим",
        category_en: "Competitive",
        keywords: "скримы скрим тренировка оппонент регламент scrims scrim opponent ruleset smoked glass",
        icon: NavIcon::Shield,
        target: FeatureTarget::Navigate { tab: Tab::Scrims, section: None },
        quick_access: false,
    },
    FeatureEntry {
        id: "ot_tournament",
        title_ru: "Турнирный оверлей (7 тем · Bo1–Bo9 + Сетка)",
        title_en: "Tournament Overlay (7 Themes · Bo1–Bo9 + Bracket)",
        subtitle_ru: "7 тем (Classic, Bracket, Showcase, Neon HUD, Blood & Ice, Gold & Silver) и редактор сетов",
        subtitle_en: "7 themes (Classic, Bracket, Showcase, Neon HUD, Blood & Ice, Gold & Silver) with Bo1–Bo9 sets",
        category_ru: "Турниры и стрим",
        category_en: "Competitive",
        keywords: "турнир сетка брекет команды бо3 бо5 бо9 tournament bracket bo1 bo3 bo5 bo7 bo9 cup",
        icon: NavIcon::Party,
        target: FeatureTarget::Navigate { tab: Tab::Tournament, section: None },
        quick_access: false,
    },
    FeatureEntry {
        id: "ot_broadcast",
        title_ru: "Трансляция матча (Broadcast · 7 тем)",
        title_en: "Broadcast Match Overlay (7 Themes)",
        subtitle_ru: "Worlds Glass, Apex Chevron, Rail, Carbon, эмблемы команд, хуки (1H/H) и генераторы",
        subtitle_en: "Worlds Glass, Apex Chevron, Rail, Carbon, team emblems, 1st hooks / total hooks & gens",
        category_ru: "Турниры и стрим",
        category_en: "Competitive",
        keywords: "трансляция бродкаст стрим worlds glass apex chevron carbon hooks gens broadcast match cast",
        icon: NavIcon::Party,
        target: FeatureTarget::Navigate { tab: Tab::Broadcast, section: None },
        quick_access: false,
    },
    FeatureEntry {
        id: "ot_countdown",
        title_ru: "Обратный отсчёт события (3 темы)",
        title_en: "Event Countdown (3 Themes)",
        subtitle_ru: "Таймер до PTB / турнира / стрима (Horizon, Strip, Clear) с переходом в LIVE NOW",
        subtitle_en: "Live countdown for PTB / tournaments / streams (Horizon, Strip, Clear) with LIVE NOW banner",
        category_ru: "Турниры и стрим",
        category_en: "Competitive",
        keywords: "обратный отсчет событие птб стрим таймер event countdown ptb horizon strip live now",
        icon: NavIcon::Timer,
        target: FeatureTarget::Navigate { tab: Tab::EventCountdown, section: None },
        quick_access: false,
    },
    FeatureEntry {
        id: "ot_ladder",
        title_ru: "Ладдер DBDLeague (6 тем + синк в 1v1)",
        title_en: "DBDLeague Ladder (6 Themes + 1v1 Sync)",
        subtitle_ru: "Ранг, ELO/PTS, винрейт, 10 последних матчей и перенос соперника в 1v1 Таймер в 1 клик",
        subtitle_en: "Rank, ELO/PTS, winrate, 10-match form dots & 1-click opponent/rank sync to 1v1 Timer",
        category_ru: "Турниры и стрим",
        category_en: "Competitive",
        keywords: "ладдер лига эло рейтинг ранг соперник синк 1v1 dbdleague ladder elo pts rank sync opponent",
        icon: NavIcon::Timer,
        target: FeatureTarget::Navigate { tab: Tab::Ladder, section: None },
        quick_access: false,
    },
];

pub(in crate::ui) fn normalize_search_text(input: &str) -> String {
    input
        .trim()
        .to_lowercase()
        .replace('ё', "е")
}

/// Converts text typed on a US QWERTY layout into the corresponding Russian ЙЦУКЕН characters.
pub(crate) fn swap_en_to_ru(input: &str) -> String {
    input
        .to_lowercase()
        .chars()
        .map(|c| match c {
            '`' | '~' => 'ё',
            'q' => 'й',
            'w' => 'ц',
            'e' => 'у',
            'r' => 'к',
            't' => 'е',
            'y' => 'н',
            'u' => 'г',
            'i' => 'ш',
            'o' => 'щ',
            'p' => 'з',
            '[' | '{' => 'х',
            ']' | '}' => 'ъ',
            'a' => 'ф',
            's' => 'ы',
            'd' => 'в',
            'f' => 'а',
            'g' => 'п',
            'h' => 'р',
            'j' => 'о',
            'k' => 'л',
            'l' => 'д',
            ';' | ':' => 'ж',
            '\'' | '"' => 'э',
            'z' => 'я',
            'x' => 'ч',
            'c' => 'с',
            'v' => 'м',
            'b' => 'и',
            'n' => 'т',
            'm' => 'ь',
            ',' | '<' => 'б',
            '.' | '>' => 'ю',
            other => other,
        })
        .collect()
}

/// Converts text typed on a Russian ЙЦУКЕН layout into the corresponding US QWERTY characters.
pub(crate) fn swap_ru_to_en(input: &str) -> String {
    input
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'ё' => '`',
            'й' => 'q',
            'ц' => 'w',
            'у' => 'e',
            'к' => 'r',
            'е' => 't',
            'н' => 'y',
            'г' => 'u',
            'ш' => 'i',
            'щ' => 'o',
            'з' => 'p',
            'х' => '[',
            'ъ' => ']',
            'ф' => 'a',
            'ы' => 's',
            'в' => 'd',
            'а' => 'f',
            'п' => 'g',
            'р' => 'h',
            'о' => 'j',
            'л' => 'k',
            'д' => 'l',
            'ж' => ';',
            'э' => '\'',
            'я' => 'z',
            'ч' => 'x',
            'с' => 'c',
            'м' => 'v',
            'и' => 'b',
            'т' => 'n',
            'ь' => 'm',
            'б' => ',',
            'ю' => '.',
            other => other,
        })
        .collect()
}

/// Bidirectional RU/EN layout-aware substring match against an already-lowercase (or raw) haystack.
pub(crate) fn search_text_matches_with_layout(haystack: &str, raw_query: &str) -> bool {
    let q = normalize_search_text(raw_query);
    if q.is_empty() {
        return true;
    }
    let hay = normalize_search_text(haystack);
    if hay.contains(&q) {
        return true;
    }
    let en_ru = normalize_search_text(&swap_en_to_ru(raw_query));
    if !en_ru.is_empty() && en_ru != q && hay.contains(&en_ru) {
        return true;
    }
    let ru_en = normalize_search_text(&swap_ru_to_en(raw_query));
    !ru_en.is_empty() && ru_en != q && hay.contains(&ru_en)
}

fn has_word_prefix(haystack: &str, token: &str) -> bool {
    haystack
        .split(|c: char| !c.is_alphanumeric() && c != ':' && c != '+')
        .any(|word| !word.is_empty() && word.starts_with(token))
}

#[derive(Debug, Clone)]
pub(in crate::ui) struct FeatureSearchResult {
    pub(in crate::ui) entry: &'static FeatureEntry,
    /// `(combo_display, localized_action_title)` when the query matched an active keybind.
    pub(in crate::ui) matched_hotkey: Option<(String, String)>,
}

fn hotkey_action_feature_id(action_id: &str) -> &'static str {
    match action_id {
        "edit" => "move_hud",
        "profile_next" => "hotkeys",
        "bw_start_pause" | "bw_stop" | "bw_preview" => "bloodweb",
        "map_toggle" | "map_rotate" | "map_detect_now" => "map_display",
        "map_next_creator" => "map_creators",
        "ds_toggle" | "ds_test" => "ds",
        "tp_toggle" => "teammate_perks",
        "t_toggle"
        | "t_main"
        | "t_pause"
        | "t_reset_round"
        | "t_undo"
        | "t_swap"
        | "t_reset_match" => "timer_1v1",
        "s_toggle" | "s_win" | "s_loss" | "s_undo" | "s_screenshot" => "streak",
        "c_toggle" => "crosshair",
        k if k.starts_with("ot_et_") => "ot_event_timers",
        _ => "hotkeys",
    }
}

fn feature_enabled_in_config(entry_id: &str, cfg: &Config) -> bool {
    match entry_id {
        "map_display" | "map_creators" => cfg.map.enabled,
        "ds" => cfg.ds.enabled,
        "teammate_perks" => cfg.tp_enabled,
        "timer_1v1" => cfg.timer.enabled,
        "pablo_chase" => cfg.chase_timer.enabled,
        "pablo_hex" => cfg.pablo_hex_tracker,
        "streak" => cfg.streak.enabled,
        "crosshair" => cfg.crosshair.enabled,
        "swf_room" | "swf_overlay" => cfg.swf_party.enabled,
        "ot_event_timers" => cfg.ui_theme.is_overlay_tools() && cfg.ot_suite.event_timers.pos.enabled,
        _ => false,
    }
}

fn combo_query_variants(raw_query: &str) -> (Option<KeyCombo>, Vec<Vec<String>>) {
    let trimmed = raw_query.trim();
    let swapped = swap_ru_to_en(trimmed);
    let parse_any = |s: &str| -> Option<KeyCombo> {
        KeyCombo::parse(s).or_else(|| {
            if s.contains(' ') && !s.contains('+') {
                let joined = s.split_whitespace().collect::<Vec<_>>().join("+");
                KeyCombo::parse(&joined)
            } else {
                None
            }
        })
    };
    let parsed = parse_any(trimmed).or_else(|| parse_any(&swapped));
    let split_parts = |s: &str| -> Vec<String> {
        s.split(|c: char| c == '+' || c.is_whitespace())
            .map(|p| p.trim().to_ascii_lowercase())
            .filter(|p| !p.is_empty())
            .map(|p| if p == "control" { "ctrl".to_owned() } else { p })
            .collect()
    };
    let mut part_sets = Vec::with_capacity(2);
    let p1 = split_parts(trimmed);
    if !p1.is_empty() {
        part_sets.push(p1);
    }
    let p2 = split_parts(&swapped);
    if !p2.is_empty() && part_sets.first() != Some(&p2) {
        part_sets.push(p2);
    }
    (parsed, part_sets)
}

fn score_bind_match(
    query_combo: Option<KeyCombo>,
    query_part_sets: &[Vec<String>],
    bind_str: &str,
) -> i32 {
    let trimmed = bind_str.trim();
    let Some(bind_combo) = KeyCombo::parse(trimmed) else {
        return 0;
    };
    if let Some(qc) = query_combo {
        if qc == bind_combo {
            let has_mod = bind_combo.ctrl || bind_combo.alt || bind_combo.shift;
            let is_single_alnum = !has_mod
                && crate::input::vk_to_name(bind_combo.vk)
                    .is_some_and(|n| n.len() == 1);
            return if is_single_alnum { 200 } else { 260 };
        }
    }
    let split_bind = |s: &str| -> Vec<String> {
        s.split('+')
            .map(|p| p.trim().to_ascii_lowercase())
            .filter(|p| !p.is_empty())
            .map(|p| if p == "control" { "ctrl".to_owned() } else { p })
            .collect()
    };
    let raw_parts = split_bind(trimmed);
    if raw_parts.is_empty() {
        return 0;
    }
    let canon_parts = crate::input::format_key_combo(
        bind_combo.ctrl,
        bind_combo.alt,
        bind_combo.shift,
        bind_combo.vk,
    )
    .map(|c| split_bind(&c))
    .filter(|p| p != &raw_parts);

    let score_against = |bind_parts: &[String]| -> i32 {
        let mut best = 0_i32;
        for q_parts in query_part_sets {
            if q_parts.is_empty() || q_parts.len() > bind_parts.len() {
                continue;
            }
            // Avoid noisy single-letter hits like "s" matching "Ctrl+Alt+S" when typing normal words.
            if q_parts.len() == 1 && q_parts[0].chars().count() < 2 {
                continue;
            }
            let mut used = vec![false; bind_parts.len()];
            let mut exact_parts = 0usize;
            let mut all_ok = true;
            for qp in q_parts {
                if let Some(idx) = bind_parts
                    .iter()
                    .enumerate()
                    .position(|(i, bp)| !used[i] && bp == qp)
                {
                    used[idx] = true;
                    exact_parts += 1;
                } else if qp.len() >= 2 {
                    if let Some(idx) = bind_parts
                        .iter()
                        .enumerate()
                        .position(|(i, bp)| !used[i] && bp.starts_with(qp))
                    {
                        used[idx] = true;
                    } else {
                        all_ok = false;
                        break;
                    }
                } else {
                    all_ok = false;
                    break;
                }
            }
            if all_ok {
                let s = if exact_parts == q_parts.len() {
                    if q_parts.len() == bind_parts.len() {
                        250
                    } else {
                        95 + (q_parts.len() as i32 * 10)
                    }
                } else {
                    72 + (q_parts.len() as i32 * 8)
                };
                best = best.max(s);
            }
        }
        best
    };

    let mut best = score_against(&raw_parts);
    if let Some(ref cp) = canon_parts {
        best = best.max(score_against(cp));
    }
    best
}

fn collect_active_binds(cfg: &Config, lang: UiLang) -> Vec<(&'static str, String, String)> {
    let mut out = Vec::with_capacity(HOTKEY_LIST.len() + 16);
    for &(id, _, _) in HOTKEY_LIST {
        if let Some(combo) = cfg.hotkey(id) {
            out.push((
                hotkey_action_feature_id(id),
                combo.to_owned(),
                crate::i18n::hotkey_title(id, lang).to_owned(),
            ));
        }
    }
    if cfg.ui_theme.is_overlay_tools() {
        for id in crate::overlay_tools::BuiltinEventTimerId::ALL {
            if let Some(slot) = cfg.ot_suite.event_timers.builtins.get(id.key()) {
                let hk = slot.hotkey.trim();
                if !hk.is_empty() {
                    out.push((
                        "ot_event_timers",
                        hk.to_owned(),
                        format!(
                            "{}: {}",
                            lang.t("Таймер события", "Event Timer"),
                            lang.t(id.name_ru(), id.name_en())
                        ),
                    ));
                }
            }
        }
        for c in &cfg.ot_suite.event_timers.custom {
            let hk = c.hotkey.trim();
            if !hk.is_empty() {
                let name = if c.name.trim().is_empty() {
                    lang.t("Свой таймер", "Custom Timer")
                } else {
                    c.name.trim()
                };
                out.push((
                    "ot_event_timers",
                    hk.to_owned(),
                    format!("{}: {}", lang.t("Таймер события", "Event Timer"), name),
                ));
            }
        }
    }
    out
}

/// Returns matching app features/actions ranked by relevance (bilingual RU + EN, `ё`-insensitive,
/// RU↔EN wrong-layout resilient, and keybind-aware).
/// When `query` is empty, returns curated quick-access items for immediate discovery.
#[cfg(test)]
pub(in crate::ui) fn search_features(query: &str, lang: UiLang) -> Vec<&'static FeatureEntry> {
    search_features_for_theme(query, lang, UiTheme::OverlayTools)
}

/// Theme-aware feature search (uses default keybinds when no `Config` is provided).
#[cfg(test)]
pub(in crate::ui) fn search_features_for_theme(
    query: &str,
    lang: UiLang,
    theme: UiTheme,
) -> Vec<&'static FeatureEntry> {
    let mut cfg = Config::default();
    cfg.ui_theme = theme;
    search_features_with_config(query, lang, &cfg)
        .into_iter()
        .map(|r| r.entry)
        .collect()
}

/// Full config-aware feature search:
/// - Bilingual RU + EN + `ё`↔`е`
/// - Bidirectional RU↔EN wrong-keyboard-layout matching (`ghbwtk` → «Прицел», `скщыырфшк` → `Crosshair`)
/// - Keybind search against active profile bindings (`F6`, `Ctrl+F5`, `Mouse4`, rebound keys, OT timer binds)
/// - Theme isolation (hides OverlayTools-exclusive modules outside OverlayTools theme)
pub(in crate::ui) fn search_features_with_config(
    query: &str,
    lang: UiLang,
    cfg: &Config,
) -> Vec<FeatureSearchResult> {
    const MAX_RESULTS: usize = 10;
    let allow_ot = cfg.ui_theme.is_overlay_tools();
    let allowed = |e: &FeatureEntry| -> bool {
        allow_ot
            || !matches!(
                e.target,
                FeatureTarget::Navigate { tab, .. } if tab.is_overlay_tools_exclusive()
            )
    };
    let norm = normalize_search_text(query);
    if norm.is_empty() {
        return FEATURE_CATALOG
            .iter()
            .filter(|e| e.quick_access && allowed(e))
            .take(MAX_RESULTS)
            .map(|entry| FeatureSearchResult {
                entry,
                matched_hotkey: None,
            })
            .collect();
    }
    let raw_tokens: Vec<&str> = query.split_whitespace().filter(|t| !t.is_empty()).collect();
    if raw_tokens.is_empty() {
        return Vec::new();
    }

    let token_variants: Vec<Vec<(String, bool)>> = raw_tokens
        .iter()
        .map(|&raw| {
            let direct = normalize_search_text(raw);
            let en_ru = normalize_search_text(&swap_en_to_ru(raw));
            let ru_en = normalize_search_text(&swap_ru_to_en(raw));
            let mut vars = Vec::with_capacity(3);
            if !direct.is_empty() {
                vars.push((direct, true));
            }
            if !en_ru.is_empty() && !vars.iter().any(|(v, _)| v == &en_ru) {
                vars.push((en_ru, false));
            }
            if !ru_en.is_empty() && !vars.iter().any(|(v, _)| v == &ru_en) {
                vars.push((ru_en, false));
            }
            vars
        })
        .collect();

    let norm_en_ru = normalize_search_text(&swap_en_to_ru(query));
    let norm_ru_en = normalize_search_text(&swap_ru_to_en(query));
    let full_variants: Vec<(&str, bool)> = {
        let mut v = vec![(norm.as_str(), true)];
        if !norm_en_ru.is_empty() && norm_en_ru != norm {
            v.push((norm_en_ru.as_str(), false));
        }
        if !norm_ru_en.is_empty() && norm_ru_en != norm && norm_ru_en != norm_en_ru {
            v.push((norm_ru_en.as_str(), false));
        }
        v
    };

    // Pre-score all active keybinds in the current config/profile, keeping each matching action
    // distinct so duplicate binds on the same feature and multi-action partial queries never collide.
    let (query_combo, query_part_sets) = combo_query_variants(query);
    let active_binds = collect_active_binds(cfg, lang);
    let mut bind_hits: HashMap<&'static str, Vec<(i32, usize, String, String)>> = HashMap::new();
    for (bind_idx, (feat_id, combo, action_label)) in active_binds.into_iter().enumerate() {
        let bs = score_bind_match(query_combo, &query_part_sets, &combo);
        if bs > 0 {
            bind_hits
                .entry(feat_id)
                .or_default()
                .push((bs, bind_idx, combo, action_label));
        }
    }

    let mut scored: Vec<(i32, usize, usize, FeatureSearchResult)> = Vec::new();
    for (idx, entry) in FEATURE_CATALOG.iter().enumerate() {
        if !allowed(entry) {
            continue;
        }
        let (title_cur, title_alt) = if lang.is_en() {
            (
                normalize_search_text(entry.title_en),
                normalize_search_text(entry.title_ru),
            )
        } else {
            (
                normalize_search_text(entry.title_ru),
                normalize_search_text(entry.title_en),
            )
        };
        let sub_cur = normalize_search_text(entry.subtitle(lang));
        let sub_alt = normalize_search_text(if lang.is_en() {
            entry.subtitle_ru
        } else {
            entry.subtitle_en
        });
        let cat_cur = normalize_search_text(entry.category(lang));
        let cat_alt = normalize_search_text(if lang.is_en() {
            entry.category_ru
        } else {
            entry.category_en
        });
        let kw = normalize_search_text(entry.keywords);

        let score_token = |tok: &str| -> i32 {
            if title_cur.starts_with(tok) {
                64
            } else if has_word_prefix(&title_cur, tok) {
                48
            } else if title_cur.contains(tok) {
                34
            } else if title_alt.starts_with(tok) {
                44
            } else if has_word_prefix(&title_alt, tok) {
                36
            } else if title_alt.contains(tok) {
                26
            } else if has_word_prefix(&kw, tok) {
                28
            } else if kw.contains(tok) {
                18
            } else if sub_cur.contains(tok) || sub_alt.contains(tok) {
                14
            } else if cat_cur.contains(tok) || cat_alt.contains(tok) {
                10
            } else {
                0
            }
        };

        let mut text_score = 0_i32;
        let mut all_matched = true;
        for vars in &token_variants {
            let mut best_tok = 0_i32;
            for (cand, is_direct) in vars {
                let raw_s = score_token(cand);
                if raw_s > 0 {
                    // Slight preference for direct layout match so real words win ties.
                    let adj = if *is_direct { raw_s } else { (raw_s - 2).max(1) };
                    best_tok = best_tok.max(adj);
                }
            }
            if best_tok == 0 {
                all_matched = false;
                break;
            }
            text_score += best_tok;
        }
        if all_matched {
            let mut phrase_bonus = 0_i32;
            for &(cand, is_direct) in &full_variants {
                let b = if title_cur.starts_with(cand) {
                    120
                } else if title_cur.contains(cand) {
                    65
                } else if title_alt.starts_with(cand) {
                    90
                } else if title_alt.contains(cand) {
                    45
                } else {
                    0
                };
                if b > 0 {
                    let adj = if is_direct { b } else { b - 4 };
                    phrase_bonus = phrase_bonus.max(adj);
                }
            }
            text_score += phrase_bonus;
        } else {
            text_score = 0;
        }

        let feature_bind_hits: Vec<(i32, usize, String, String)> = bind_hits
            .remove(entry.id)
            .unwrap_or_default()
            .into_iter()
            .filter(|(bs, _, _, _)| *bs > 0 && (*bs >= text_score || text_score == 0))
            .collect();
        if !feature_bind_hits.is_empty() {
            let enabled_bonus = if feature_enabled_in_config(entry.id, cfg) {
                5
            } else {
                0
            };
            for (bs, bind_idx, combo, label) in feature_bind_hits {
                scored.push((
                    bs.max(text_score) + enabled_bonus,
                    idx,
                    bind_idx,
                    FeatureSearchResult {
                        entry,
                        matched_hotkey: Some((combo, label)),
                    },
                ));
            }
        } else if text_score > 0 {
            scored.push((
                text_score,
                idx,
                0,
                FeatureSearchResult {
                    entry,
                    matched_hotkey: None,
                },
            ));
        }
    }

    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    scored
        .into_iter()
        .take(MAX_RESULTS)
        .map(|(_, _, _, res)| res)
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::ui) enum PendingPositionReset {
    All,
    Single(OverlayPosSlot),
}

#[derive(Default)]
pub(in crate::ui) struct TopbarToolsState {
    pub(in crate::ui) search_query: String,
    pub(in crate::ui) search_open: bool,
    pub(in crate::ui) search_selected: usize,
    pub(in crate::ui) search_focus_requested: bool,
    pub(in crate::ui) search_select_all_requested: bool,
    pub(in crate::ui) search_just_opened: bool,
    pub(in crate::ui) reset_pos_open: bool,
    pub(in crate::ui) reset_pos_just_opened: bool,
    pub(in crate::ui) pending_reset_confirm: Option<PendingPositionReset>,
    pub(in crate::ui) reset_feedback: Option<(String, Instant)>,
}

impl TopbarToolsState {
    pub(in crate::ui) fn open_search(&mut self) {
        self.search_open = true;
        self.search_focus_requested = true;
        self.search_select_all_requested = true;
        self.search_just_opened = true;
        self.reset_pos_open = false;
        self.pending_reset_confirm = None;
    }

    pub(in crate::ui) fn close_search(&mut self, clear_query: bool) {
        self.search_open = false;
        self.search_selected = 0;
        self.search_focus_requested = false;
        self.search_select_all_requested = false;
        self.search_just_opened = false;
        if clear_query {
            self.search_query.clear();
        }
    }

    pub(in crate::ui) fn open_reset_positions(&mut self) {
        self.reset_pos_open = true;
        self.reset_pos_just_opened = true;
        self.pending_reset_confirm = None;
        self.search_open = false;
        self.search_focus_requested = false;
        self.search_select_all_requested = false;
    }

    pub(in crate::ui) fn close_popovers(&mut self) {
        self.search_open = false;
        self.search_focus_requested = false;
        self.search_select_all_requested = false;
        self.search_just_opened = false;
        if self.reset_pos_open {
            self.reset_pos_open = false;
            self.reset_pos_just_opened = false;
            self.pending_reset_confirm = None;
        }
    }

    pub(in crate::ui) fn close_all(&mut self) {
        self.close_popovers();
        self.search_query.clear();
        self.search_selected = 0;
    }

    pub(in crate::ui) fn note_reset_feedback(&mut self, msg: String) {
        self.reset_feedback = Some((msg, Instant::now()));
    }

    pub(in crate::ui) fn active_reset_feedback(&mut self) -> Option<&str> {
        if self
            .reset_feedback
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() >= Duration::from_secs(2))
        {
            self.reset_feedback = None;
        }
        self.reset_feedback.as_ref().map(|(msg, _)| msg.as_str())
    }

    pub(in crate::ui) fn has_active_feedback(&self) -> bool {
        self.reset_feedback
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() < Duration::from_secs(2))
    }
}

fn popover_card_chrome(palette: UiPalette) -> (Color32, Stroke) {
    if palette.glass {
        (
            Color32::from_rgba_unmultiplied(16, 20, 28, 238),
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(204, 222, 248, 56)),
        )
    } else {
        (palette.card, Stroke::new(1.0_f32, palette.strong_border))
    }
}

impl DbdSuiteApp {
    pub(in crate::ui) fn sync_ui_search_open_flag(&self) {
        let now_open = self.topbar_tools.search_open;
        if self.shared.read_or_recover().ui_search_open != now_open {
            self.shared.write_or_recover().ui_search_open = now_open;
        }
    }

    pub(in crate::ui) fn toggle_ui_lang(&mut self, ctx: &egui::Context) {
        {
            let mut s = self.shared.write_or_recover();
            s.cfg.ui_lang = if s.cfg.ui_lang.is_en() {
                UiLang::Ru
            } else {
                UiLang::En
            };
            let new_lang = s.cfg.ui_lang;
            let refreshed_title = s.loaded_map.as_ref().and_then(|map| {
                s.map_catalog
                    .entries
                    .iter()
                    .find(|e| e.file_path == map.file_path)
                    .map(|entry| entry.overlay_title_for(new_lang))
            });
            if let (Some(map), Some(title)) = (s.loaded_map.as_mut(), refreshed_title) {
                map.title = title;
            }
            s.overlays_dirty = true;
        }
        self.mark_dirty();
        ctx.request_repaint();
    }

    pub(in crate::ui) fn toggle_obs_hide(&mut self, ctx: &egui::Context) {
        {
            let mut s = self.shared.write_or_recover();
            s.cfg.exclude_from_capture = !s.cfg.exclude_from_capture;
            s.overlay_error = None;
        }
        self.mark_dirty();
        ctx.request_repaint();
    }

    pub(in crate::ui) fn toggle_dbd_only(&mut self, ctx: &egui::Context) {
        {
            let mut s = self.shared.write_or_recover();
            s.cfg.only_when_dbd_active = !s.cfg.only_when_dbd_active;
        }
        self.mark_dirty();
        ctx.request_repaint();
    }

    pub(in crate::ui) fn toggle_move_hud(&mut self, ctx: &egui::Context) {
        {
            let mut s = self.shared.write_or_recover();
            s.cfg.edit_mode = !s.cfg.edit_mode;
            if s.cfg.edit_mode {
                s.layout_studio_mode = false;
            }
        }
        self.mark_dirty();
        ctx.request_repaint();
    }

    pub(in crate::ui) fn toggle_hud_editor(&mut self, ctx: &egui::Context) {
        let mut s = self.shared.write_or_recover();
        s.layout_studio_mode = !s.layout_studio_mode;
        if s.layout_studio_mode {
            s.cfg.edit_mode = false;
        }
        s.overlays_dirty = true;
        ctx.request_repaint();
    }

    pub(in crate::ui) fn apply_profile_action(&mut self, ctx: &egui::Context, id: ModeProfileId) {
        self.topbar_tools.pending_reset_confirm = None;
        let reload = self.shared.write_or_recover().apply_mode_profile(id);
        if reload {
            reload_portrait_async(&self.shared, self.root.clone());
        }
        self.mark_dirty();
        ctx.request_repaint();
    }

    pub(in crate::ui) fn draw_topbar_feature_search_box(
        &mut self,
        ui: &mut egui::Ui,
        palette: UiPalette,
        lang: UiLang,
        width: f32,
    ) -> egui::Rect {
        let total_w = width.max(64.0);
        let h = 26.0_f32;
        let bg_slot = ui.painter().add(egui::Shape::Noop);
        let hint = if total_w >= 165.0 {
            lang.t("Поиск функций…", "Search features…")
        } else {
            lang.t("Поиск…", "Search…")
        };
        let show_shortcut_hint = self.topbar_tools.search_query.is_empty() && total_w >= 186.0;
        let show_clear = !self.topbar_tools.search_query.is_empty();

        let alloc = ui.scope_builder(egui::UiBuilder::new().sense(egui::Sense::CLICK), |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(total_w, h),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_size(Vec2::new(total_w, h));
                    ui.set_max_size(Vec2::new(total_w, h));
                    ui.spacing_mut().item_spacing.x = 5.0;
                    ui.add_space(8.0);
                    let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(13.0), egui::Sense::hover());
                    if ui.is_rect_visible(icon_rect) {
                        let c = icon_rect.center() + egui::vec2(-1.0, -1.0);
                        let st = Stroke::new(
                            1.35_f32,
                            if self.topbar_tools.search_open {
                                palette.accent
                            } else {
                                palette.muted
                            },
                        );
                        ui.painter().circle_stroke(c, 3.8, st);
                        ui.painter().line_segment(
                            [c + egui::vec2(2.7, 2.7), c + egui::vec2(5.1, 5.1)],
                            st,
                        );
                    }
                    let right_reserve = if show_clear {
                        24.0
                    } else if show_shortcut_hint {
                        44.0
                    } else {
                        8.0
                    };
                    let field_w = (total_w - 8.0 - 13.0 - 10.0 - right_reserve).max(32.0);
                    let mut te_out = ui
                        .allocate_ui_with_layout(
                            Vec2::new(field_w, 20.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.set_min_size(Vec2::new(field_w, 20.0));
                                ui.set_max_size(Vec2::new(field_w, 20.0));
                                let mut te = egui::TextEdit::singleline(
                                    &mut self.topbar_tools.search_query,
                                )
                                .id(egui::Id::new(TOPBAR_SEARCH_INPUT_ID))
                                .frame(false)
                                .margin(egui::Margin::ZERO)
                                .desired_width(field_w)
                                .clip_text(true)
                                .font(egui::FontId::proportional(11.8))
                                .hint_text(RichText::new(hint).size(11.6).color(palette.muted))
                                .vertical_align(egui::Align::Center);
                                if !palette.glass {
                                    te = te.text_color(palette.text);
                                }
                                te.show(ui)
                            },
                        )
                        .inner;
                    let te_resp = &mut te_out.response;
                    if self.topbar_tools.search_focus_requested {
                        if ui.is_enabled() {
                            te_resp.request_focus();
                        }
                        self.topbar_tools.search_focus_requested = false;
                    }
                    if self.topbar_tools.search_select_all_requested {
                        self.topbar_tools.search_select_all_requested = false;
                        if ui.is_enabled() {
                            let len = self.topbar_tools.search_query.chars().count();
                            if len > 0 {
                                te_out.state.cursor.set_char_range(Some(
                                    egui::text::CCursorRange::two(
                                        egui::text::CCursor::new(0),
                                        egui::text::CCursor::new(len),
                                    ),
                                ));
                                te_out.state.store(ui.ctx(), te_out.response.id);
                            }
                        }
                    }
                    let mut clr_hovered = false;
                    if show_clear {
                        let clr = ui
                            .add(
                                egui::Button::new(
                                    RichText::new("×").size(13.0).color(palette.secondary),
                                )
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(R_MICRO))
                                .min_size(Vec2::new(16.0, 16.0)),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        clr_hovered = clr.hovered();
                        if clr.clicked() {
                            self.topbar_tools.search_query.clear();
                            self.topbar_tools.search_selected = 0;
                            self.topbar_tools.search_open = true;
                            self.topbar_tools.reset_pos_open = false;
                            self.topbar_tools.search_just_opened = true;
                            te_out.response.request_focus();
                            te_out.response.mark_changed();
                        }
                    } else if show_shortcut_hint {
                        // Non-selectable so hovering/clicking the "Ctrl+K" hint passes through to `bg_resp`.
                        ui.add(
                            egui::Label::new(
                                RichText::new("Ctrl+K")
                                    .monospace()
                                    .size(9.6)
                                    .color(palette.muted),
                            )
                            .selectable(false),
                        );
                    }
                    (te_out.response, clr_hovered)
                },
            )
            .inner
        });

        let bg_resp = alloc.response;
        let frame_rect = bg_resp.rect;
        let (te_resp, clr_hovered) = alloc.inner;
        let enabled = ui.is_enabled();
        let frame_hovered = enabled && (bg_resp.hovered() || te_resp.hovered() || clr_hovered);
        if enabled && bg_resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
        }
        if enabled && bg_resp.clicked() {
            te_resp.request_focus();
            self.topbar_tools.search_open = true;
            self.topbar_tools.reset_pos_open = false;
            self.topbar_tools.search_just_opened = true;
        }
        if enabled && (te_resp.gained_focus() || te_resp.clicked()) {
            self.topbar_tools.search_open = true;
            self.topbar_tools.reset_pos_open = false;
            self.topbar_tools.search_just_opened = true;
        }
        if enabled && te_resp.changed() {
            self.topbar_tools.search_open = true;
            self.topbar_tools.reset_pos_open = false;
            self.topbar_tools.search_selected = 0;
        }

        if ui.is_rect_visible(frame_rect) {
            let focused = te_resp.has_focus() || self.topbar_tools.search_open;
            let stroke = if focused {
                Stroke::new(1.3_f32, palette.accent)
            } else if frame_hovered {
                Stroke::new(1.0_f32, palette.strong_border)
            } else {
                Stroke::new(1.0_f32, palette.border)
            };
            ui.painter().set(
                bg_slot,
                egui::Shape::Rect(egui::epaint::RectShape::new(
                    frame_rect,
                    CornerRadius::same(R_CONTROL),
                    palette.track,
                    stroke,
                    egui::StrokeKind::Inside,
                )),
            );
            if palette.glass {
                crate::glass_scene::control(ui, frame_rect, f32::from(R_CONTROL));
            }
        }
        frame_rect
    }

    fn feature_live_badge(
        &self,
        target: FeatureTarget,
        palette: UiPalette,
        lang: UiLang,
    ) -> Option<(String, Color32, Color32)> {
        let s = self.shared.read_or_recover();
        let idle_bg = Color32::from_rgba_unmultiplied(
            palette.status_idle.r(),
            palette.status_idle.g(),
            palette.status_idle.b(),
            34,
        );
        let on_off = |on: bool| {
            if on {
                (lang.t("ВКЛ", "ON").to_owned(), palette.success_bg, palette.status_ok)
            } else {
                (lang.t("ВЫКЛ", "OFF").to_owned(), idle_bg, palette.status_idle)
            }
        };
        match target {
            FeatureTarget::OpenResetPositions => {
                let n = s.cfg.custom_overlay_position_count();
                if n > 0 {
                    Some((
                        if lang.is_en() {
                            format!("{n} moved")
                        } else {
                            format!("смещ.: {n}")
                        },
                        Color32::from_rgb(46, 36, 18),
                        palette.status_warn,
                    ))
                } else {
                    None
                }
            }
            FeatureTarget::ToggleHudEditor => Some(on_off(s.layout_studio_mode)),
            FeatureTarget::ToggleMoveHud => Some(on_off(s.cfg.edit_mode)),
            FeatureTarget::ToggleObsHide => Some(on_off(s.cfg.exclude_from_capture)),
            FeatureTarget::ToggleDbdOnly => Some(on_off(s.cfg.only_when_dbd_active)),
            FeatureTarget::ToggleLang => Some((
                if s.cfg.ui_lang.is_en() { "EN" } else { "RU" }.to_owned(),
                idle_bg,
                if palette.quiet { palette.secondary } else { palette.status_ok },
            )),
            FeatureTarget::ApplyProfile(id) if s.cfg.active_profile == Some(id) => {
                Some((lang.t("Активен", "Active").to_owned(), palette.success_bg, palette.status_ok))
            }
            _ => None,
        }
    }

    pub(in crate::ui) fn ui_feature_search_popup(
        &mut self,
        ctx: &egui::Context,
        palette: UiPalette,
        lang: UiLang,
        anchor: egui::Rect,
        kb_nav: bool,
    ) -> Option<&'static FeatureEntry> {
        let screen = ctx.screen_rect();
        if !screen.is_positive() {
            return None;
        }
        let pointer_moved = ctx.input(|i| i.pointer.delta().length_sq() > 0.25);
        let results = {
            let s = self.shared.read_or_recover();
            search_features_with_config(&self.topbar_tools.search_query, lang, &s.cfg)
        };
        if results.is_empty() {
            self.topbar_tools.search_selected = 0;
        } else {
            self.topbar_tools.search_selected =
                self.topbar_tools.search_selected.min(results.len() - 1);
        }

        let popup_w = 404.0_f32.min((screen.width() - 24.0).max(240.0));
        let pos_x = anchor.left().clamp(
            screen.left() + 12.0,
            (screen.right() - popup_w - 12.0).max(screen.left() + 12.0),
        );
        let pos_y =
            (anchor.bottom() + 6.0).min((screen.bottom() - 140.0).max(screen.top() + 8.0));
        let max_scroll_h = (screen.bottom() - pos_y - 68.0).clamp(150.0, 336.0);
        let (card_fill, card_stroke) = popover_card_chrome(palette);

        let mut activated: Option<&'static FeatureEntry> = None;
        let area_resp = egui::Area::new(egui::Id::new("topbar_feature_search_popup"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::Pos2::new(pos_x, pos_y))
            .fade_in(false)
            .interactable(true)
            .show(ctx, |ui| {
                let glass_slot = palette.glass.then(|| ui.painter().add(egui::Shape::Noop));
                let card = egui::Frame::new()
                    .fill(card_fill)
                    .stroke(card_stroke)
                    .corner_radius(CornerRadius::same(R_CARD))
                    .shadow(egui::Shadow {
                        offset: [0, 12],
                        blur: 28,
                        spread: 0,
                        color: Color32::from_black_alpha(148),
                    })
                    .inner_margin(egui::Margin::symmetric(10, 9))
                    .show(ui, |ui| {
                        let inner_w = (popup_w - 20.0).max(180.0);
                        ui.set_width(inner_w);
                        ui.set_max_width(inner_w);
                        ui.horizontal(|ui| {
                            let header_txt = if self.topbar_tools.search_query.trim().is_empty() {
                                lang.t("БЫСТРЫЙ ДОСТУП", "QUICK ACCESS").to_owned()
                            } else if lang.is_en() {
                                format!("RESULTS ({})", results.len())
                            } else {
                                format!("НАЙДЕНО ({})", results.len())
                            };
                            ui.label(text_medium(&header_txt, 10.2, palette.muted));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(
                                    RichText::new(
                                        lang.t("↑↓ выбор · Enter · Esc", "↑↓ move · Enter · Esc"),
                                    )
                                    .size(10.0)
                                    .color(palette.muted),
                                );
                            });
                        });
                        ui.add_space(6.0);
                        if results.is_empty() {
                            ui.add_space(10.0);
                            let q = self.topbar_tools.search_query.trim();
                            let msg = if lang.is_en() {
                                format!("No features found for \"{q}\"")
                            } else {
                                format!("Ничего не найдено по запросу «{q}»")
                            };
                            ui.vertical_centered(|ui| {
                                ui.label(RichText::new(msg).size(12.2).color(palette.secondary));
                                ui.add_space(3.0);
                                ui.label(
                                    RichText::new(lang.t(
                                        "Попробуйте: сброс позиций, прицел, карта, 4:3, F6, Ctrl+F5",
                                        "Try: reset positions, crosshair, map, 4:3, F6, Ctrl+F5",
                                    ))
                                    .size(11.0)
                                    .color(palette.muted),
                                );
                            });
                            ui.add_space(10.0);
                        } else {
                            let row_step = 45.0_f32;
                            let desired_h = (results.len() as f32 * row_step - 3.0).max(42.0);
                            let scroll_h = desired_h.min(max_scroll_h);
                            egui::ScrollArea::vertical()
                                .id_salt("topbar_feature_search_scroll")
                                .min_scrolled_height(scroll_h)
                                .max_height(scroll_h)
                                .auto_shrink([false, false])
                                .scroll_bar_visibility(
                                    egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
                                )
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.spacing_mut().item_spacing.y = 3.0;
                                    for (idx, res) in results.iter().enumerate() {
                                        let entry = res.entry;
                                        let selected = idx == self.topbar_tools.search_selected;
                                        let live_badge = self.feature_live_badge(entry.target, palette, lang);
                                        let row_w = ui.available_width().max(120.0);
                                        let (rect, resp) = ui
                                            .push_id((entry.id, idx), |ui| {
                                                ui.allocate_exact_size(
                                                    Vec2::new(row_w, 42.0),
                                                    egui::Sense::click(),
                                                )
                                            })
                                            .inner;
                                        let hovered = resp.hovered();
                                        if hovered && pointer_moved && !kb_nav {
                                            self.topbar_tools.search_selected = idx;
                                        }
                                        if kb_nav && selected {
                                            resp.scroll_to_me(None);
                                        }
                                        if ui.is_rect_visible(rect) {
                                            let painter = ui.painter();
                                            let fill = if selected {
                                                palette.active
                                            } else if hovered {
                                                palette.hover
                                            } else {
                                                Color32::TRANSPARENT
                                            };
                                            if fill.a() > 0 {
                                                painter.rect_filled(
                                                    rect,
                                                    CornerRadius::same(R_CONTROL),
                                                    fill,
                                                );
                                            }
                                            let icon_box = egui::Rect::from_center_size(
                                                egui::Pos2::new(rect.left() + 18.0, rect.center().y),
                                                Vec2::splat(24.0),
                                            );
                                            let icon_bg = if selected {
                                                Color32::from_rgba_unmultiplied(
                                                    palette.accent.r(),
                                                    palette.accent.g(),
                                                    palette.accent.b(),
                                                    36,
                                                )
                                            } else {
                                                palette.track
                                            };
                                            painter.rect_filled(
                                                icon_box,
                                                CornerRadius::same(R_CONTROL),
                                                icon_bg,
                                            );
                                            let icon_col = if selected {
                                                palette.accent
                                            } else {
                                                palette.secondary
                                            };
                                            if entry.target == FeatureTarget::OpenResetPositions {
                                                crate::ui_kit::draw_reset_arrow_icon(
                                                    painter,
                                                    icon_box.center(),
                                                    icon_col,
                                                );
                                            } else {
                                                crate::ui_kit::draw_nav_icon_scaled(
                                                    painter,
                                                    icon_box.center(),
                                                    entry.icon,
                                                    icon_col,
                                                    selected,
                                                    0.88,
                                                );
                                            }

                                            let (badge_txt, badge_bg, badge_fg, badge_mono) =
                                                if let Some((ref combo, _)) = res.matched_hotkey {
                                                    (
                                                        combo.clone(),
                                                        if selected {
                                                            Color32::from_rgba_unmultiplied(
                                                                palette.accent.r(),
                                                                palette.accent.g(),
                                                                palette.accent.b(),
                                                                44,
                                                            )
                                                        } else {
                                                            palette.active
                                                        },
                                                        palette.accent_on_container,
                                                        true,
                                                    )
                                                } else if let Some((txt, bg, fg)) = live_badge {
                                                    (txt, bg, fg, false)
                                                } else {
                                                    (
                                                        entry.category(lang).to_owned(),
                                                        palette.track,
                                                        palette.muted,
                                                        false,
                                                    )
                                                };
                                            let badge_font = if badge_mono {
                                                egui::FontId::monospace(10.0)
                                            } else {
                                                font_medium(10.0)
                                            };
                                            let badge_max_text_w = (row_w * 0.42 - 12.0).max(48.0);
                                            let mut badge_job = egui::text::LayoutJob::single_section(
                                                badge_txt,
                                                egui::TextFormat::simple(badge_font, badge_fg),
                                            );
                                            badge_job.wrap = egui::text::TextWrapping {
                                                max_width: badge_max_text_w,
                                                max_rows: 1,
                                                break_anywhere: true,
                                                overflow_character: Some('…'),
                                            };
                                            let badge_galley = painter.layout_job(badge_job);
                                            let badge_w =
                                                badge_galley.size().x.min(badge_max_text_w) + 12.0;
                                            let badge_rect = egui::Rect::from_min_size(
                                                egui::Pos2::new(
                                                    rect.right() - badge_w - 8.0,
                                                    rect.center().y - 9.0,
                                                ),
                                                Vec2::new(badge_w, 18.0),
                                            );
                                            painter.rect_filled(
                                                badge_rect,
                                                CornerRadius::same(R_MICRO),
                                                badge_bg,
                                            );
                                            painter.galley(
                                                egui::Pos2::new(
                                                    badge_rect.left() + 6.0,
                                                    badge_rect.center().y
                                                        - badge_galley.size().y * 0.5,
                                                ),
                                                badge_galley,
                                                badge_fg,
                                            );

                                            let text_max_w =
                                                (badge_rect.left() - 8.0 - (rect.left() + 36.0))
                                                    .max(40.0);
                                            let title_col = if selected {
                                                palette.accent_on_container
                                            } else {
                                                palette.text
                                            };
                                            let layout_single = |txt: &str, font: egui::FontId, col: Color32| {
                                                let mut job = egui::text::LayoutJob::single_section(
                                                    txt.to_owned(),
                                                    egui::TextFormat::simple(font, col),
                                                );
                                                job.wrap = egui::text::TextWrapping {
                                                    max_width: text_max_w,
                                                    max_rows: 1,
                                                    break_anywhere: true,
                                                    overflow_character: Some('…'),
                                                };
                                                painter.layout_job(job)
                                            };
                                            let title_galley = layout_single(
                                                entry.title(lang),
                                                font_medium(12.4),
                                                title_col,
                                            );
                                            let sub_text = res
                                                .matched_hotkey
                                                .as_ref()
                                                .map_or(entry.subtitle(lang), |(_, act)| act.as_str());
                                            let sub_galley = layout_single(
                                                sub_text,
                                                egui::FontId::proportional(10.8),
                                                palette.muted,
                                            );
                                            painter.galley(
                                                egui::Pos2::new(
                                                    rect.left() + 36.0,
                                                    rect.top() + 13.0 - title_galley.size().y * 0.5,
                                                ),
                                                title_galley,
                                                title_col,
                                            );
                                            painter.galley(
                                                egui::Pos2::new(
                                                    rect.left() + 36.0,
                                                    rect.bottom() - 12.0 - sub_galley.size().y * 0.5,
                                                ),
                                                sub_galley,
                                                palette.muted,
                                            );
                                        }
                                        let resp =
                                            resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                                        if resp.clicked() {
                                            activated = Some(entry);
                                        }
                                    }
                                });
                        }
                    });
                if let Some(slot) = glass_slot {
                    ui.painter().set(
                        slot,
                        crate::ui_kit::glass_surface(ui, card.response.rect, f32::from(R_CARD)),
                    );
                }
            });

        if activated.is_none() && !self.topbar_tools.search_just_opened {
            let popup_rect = area_resp.response.rect;
            let clicked_outside = ctx.input(|i| {
                i.pointer.any_pressed()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|p| !anchor.contains(p) && !popup_rect.contains(p))
            });
            if clicked_outside {
                self.topbar_tools.close_search(false);
                surrender_topbar_search_focus(ctx);
            }
        }
        activated
    }

    pub(in crate::ui) fn execute_feature_target(
        &mut self,
        ctx: &egui::Context,
        target: FeatureTarget,
        glass: bool,
    ) {
        self.topbar_tools.close_search(true);
        surrender_topbar_search_focus(ctx);
        match target {
            FeatureTarget::Navigate { tab, section } => {
                self.select_tab(ctx, tab, glass);
                if let Some(key) = section {
                    ctx.data_mut(|data| {
                        data.insert_temp(egui::Id::new("glass-section-request"), key);
                    });
                }
                ctx.request_repaint();
            }
            FeatureTarget::OpenResetPositions => {
                self.topbar_tools.open_reset_positions();
                ctx.request_repaint();
            }
            FeatureTarget::ToggleHudEditor => self.toggle_hud_editor(ctx),
            FeatureTarget::ToggleMoveHud => self.toggle_move_hud(ctx),
            FeatureTarget::ToggleObsHide => self.toggle_obs_hide(ctx),
            FeatureTarget::ToggleDbdOnly => self.toggle_dbd_only(ctx),
            FeatureTarget::ToggleLang => self.toggle_ui_lang(ctx),
            FeatureTarget::ApplyProfile(id) => self.apply_profile_action(ctx, id),
            FeatureTarget::StartTutorial => self.start_tutorial_from_settings(ctx),
        }
    }

    #[cfg(test)]
    pub(in crate::ui) fn has_undo_positions_for_active_profile(&self) -> bool {
        let s = self.shared.read_or_recover();
        s.has_reset_undo_for(s.cfg.active_profile)
    }

    pub(in crate::ui) fn request_position_reset(
        &mut self,
        target: PendingPositionReset,
        lang: UiLang,
    ) {
        let has_custom = {
            let s = self.shared.read_or_recover();
            match target {
                PendingPositionReset::All => s.cfg.custom_overlay_position_count() > 0,
                PendingPositionReset::Single(slot) => s.cfg.is_overlay_position_custom(slot),
            }
        };
        if has_custom {
            self.topbar_tools.pending_reset_confirm = Some(target);
        } else {
            self.topbar_tools.pending_reset_confirm = None;
            self.topbar_tools.note_reset_feedback(
                lang.t("Все позиции уже по умолчанию", "All positions already at default")
                    .to_owned(),
            );
        }
    }

    pub(in crate::ui) fn cancel_position_reset(&mut self) {
        self.topbar_tools.pending_reset_confirm = None;
    }

    pub(in crate::ui) fn confirm_position_reset(
        &mut self,
        ctx: &egui::Context,
        lang: UiLang,
    ) -> bool {
        let Some(target) = self.topbar_tools.pending_reset_confirm.take() else {
            return false;
        };
        let changed = {
            let mut s = self.shared.write_or_recover();
            let before = s.cfg.snapshot_overlay_positions();
            match target {
                PendingPositionReset::All => {
                    for &slot in OverlayPosSlot::slots_for_theme(s.cfg.ui_theme) {
                        let _ = s.cfg.reset_overlay_position(slot);
                    }
                }
                PendingPositionReset::Single(slot) => {
                    let _ = s.cfg.reset_overlay_position(slot);
                }
            }
            let changed = s.cfg.snapshot_overlay_positions() != before;
            if changed {
                s.push_reset_undo(target, before);
                s.overlays_dirty = true;
            }
            changed
        };
        if changed {
            crate::overlay::placement::invalidate_recorded_placements();
            self.mark_dirty();
            let msg = match target {
                PendingPositionReset::All => {
                    lang.t("Все позиции сброшены", "All positions reset").to_owned()
                }
                PendingPositionReset::Single(slot) => {
                    if lang.is_en() {
                        format!("Reset: {}", slot.label(lang))
                    } else {
                        format!("Сброшено: {}", slot.label(lang))
                    }
                }
            };
            self.topbar_tools.note_reset_feedback(msg);
            ctx.request_repaint();
        }
        changed
    }

    pub(in crate::ui) fn restore_previous_overlay_positions(
        &mut self,
        ctx: &egui::Context,
        lang: UiLang,
    ) -> bool {
        self.topbar_tools.pending_reset_confirm = None;
        let restored = self
            .shared
            .write_or_recover()
            .restore_last_reset_positions();
        if restored {
            self.topbar_tools.note_reset_feedback(
                lang.t("Предыдущая раскладка возвращена", "Previous layout restored")
                    .to_owned(),
            );
            ctx.request_repaint();
        }
        restored
    }

    pub(in crate::ui) fn ui_reset_positions_popover(
        &mut self,
        ctx: &egui::Context,
        palette: UiPalette,
        lang: UiLang,
        anchor: egui::Rect,
    ) {
        let screen = ctx.screen_rect();
        if !screen.is_positive() {
            return;
        }
        let popup_w = 304.0_f32.min((screen.width() - 24.0).max(230.0));
        let pos_x = (anchor.right() - popup_w).clamp(
            screen.left() + 12.0,
            (screen.right() - popup_w - 12.0).max(screen.left() + 12.0),
        );
        let pos_y =
            (anchor.bottom() + 6.0).min((screen.bottom() - 220.0).max(screen.top() + 8.0));
        let (card_fill, card_stroke) = popover_card_chrome(palette);

        let (has_undo, slot_states): (bool, Vec<(OverlayPosSlot, bool)>) = {
            let s = self.shared.read_or_recover();
            (
                s.has_reset_undo_for(s.cfg.active_profile),
                OverlayPosSlot::slots_for_theme(s.cfg.ui_theme)
                    .iter()
                    .map(|&slot| (slot, s.cfg.is_overlay_position_custom(slot)))
                    .collect(),
            )
        };
        let custom_count = slot_states.iter().filter(|(_, custom)| *custom).count();
        let pending_confirm = self.topbar_tools.pending_reset_confirm;
        let extra_footer_h = if pending_confirm.is_some() {
            96.0
        } else if has_undo {
            38.0
        } else {
            0.0
        };
        let max_rows_h = (screen.bottom() - pos_y - 126.0 - extra_footer_h).max(96.0);
        let feedback = self.topbar_tools.active_reset_feedback().map(str::to_owned);

        let mut request_target: Option<PendingPositionReset> = None;
        let mut confirm_now = false;
        let mut cancel_now = false;
        let mut restore_now = false;
        let area_resp = egui::Area::new(egui::Id::new("topbar_reset_positions_popover"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::Pos2::new(pos_x, pos_y))
            .fade_in(false)
            .interactable(true)
            .show(ctx, |ui| {
                let glass_slot = palette.glass.then(|| ui.painter().add(egui::Shape::Noop));
                let card = egui::Frame::new()
                    .fill(card_fill)
                    .stroke(card_stroke)
                    .corner_radius(CornerRadius::same(R_CARD))
                    .shadow(egui::Shadow {
                        offset: [0, 12],
                        blur: 28,
                        spread: 0,
                        color: Color32::from_black_alpha(148),
                    })
                    .inner_margin(egui::Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        let inner_w = (popup_w - 24.0).max(180.0);
                        ui.set_width(inner_w);
                        ui.set_max_width(inner_w);
                        ui.horizontal(|ui| {
                            ui.label(text_semibold(
                                lang.t("Позиции оверлеев", "Overlay Positions"),
                                13.0,
                                palette.text,
                            ));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let (badge_txt, badge_bg, badge_fg) = if custom_count > 0 {
                                    (
                                        if lang.is_en() {
                                            format!("{custom_count} moved")
                                        } else {
                                            format!("смещено: {custom_count}")
                                        },
                                        Color32::from_rgb(46, 36, 18),
                                        palette.status_warn,
                                    )
                                } else {
                                    (
                                        lang.t("По умолчанию", "Default").to_owned(),
                                        palette.success_bg,
                                        palette.status_ok,
                                    )
                                };
                                egui::Frame::new()
                                    .fill(badge_bg)
                                    .corner_radius(CornerRadius::same(R_MICRO))
                                    .inner_margin(egui::Margin::symmetric(6, 2))
                                    .show(ui, |ui| {
                                        ui.label(text_medium(&badge_txt, 10.4, badge_fg));
                                    });
                            });
                        });
                        if let Some(msg) = feedback.as_deref() {
                            ui.add_space(4.0);
                            ui.label(text_medium(&format!("✓ {msg}"), 11.2, palette.status_ok));
                        }
                        row_divider(ui);
                        egui::ScrollArea::vertical()
                            .id_salt("topbar_reset_positions_scroll")
                            .max_height(max_rows_h)
                            .auto_shrink([false, true])
                            .scroll_bar_visibility(
                                egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
                            )
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                for (slot, is_custom) in slot_states {
                                    let armed = pending_confirm
                                        == Some(PendingPositionReset::Single(slot));
                                    ui.horizontal(|ui| {
                                        ui.set_min_height(24.0);
                                        status_dot(
                                            ui,
                                            if is_custom { palette.status_warn } else { palette.status_idle },
                                        );
                                        ui.label(
                                            RichText::new(slot.label(lang)).size(12.2).color(
                                                if armed {
                                                    palette.status_warn
                                                } else if is_custom {
                                                    palette.text
                                                } else {
                                                    palette.secondary
                                                },
                                            ),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if is_custom {
                                                    if secondary_button(
                                                        ui,
                                                        lang.t("Сбросить", "Reset"),
                                                        Vec2::new(0.0, 21.0),
                                                    )
                                                    .clicked()
                                                    {
                                                        request_target =
                                                            Some(PendingPositionReset::Single(slot));
                                                    }
                                                } else {
                                                    ui.label(
                                                        RichText::new(
                                                            lang.t("По умолч.", "Default"),
                                                        )
                                                        .size(11.0)
                                                        .color(palette.muted),
                                                    );
                                                }
                                            },
                                        );
                                    });
                                }
                            });
                        row_divider(ui);
                        if let Some(target) = pending_confirm {
                            let (warn_fill, warn_stroke) = if palette.quiet {
                                (palette.track, palette.status_warn)
                            } else {
                                (
                                    Color32::from_rgba_unmultiplied(245, 158, 11, 20),
                                    Color32::from_rgba_unmultiplied(245, 158, 11, 110),
                                )
                            };
                            let warn_txt = match target {
                                PendingPositionReset::All => {
                                    if lang.is_en() {
                                        format!(
                                            "Reset all moved overlays ({custom_count}) to default? You can restore the layout in 1 click."
                                        )
                                    } else {
                                        format!(
                                            "Сбросить все смещённые позиции ({custom_count}) к стандартным? Вернуть раскладку можно будет в 1 клик."
                                        )
                                    }
                                }
                                PendingPositionReset::Single(slot) => {
                                    if lang.is_en() {
                                        format!(
                                            "Reset \"{}\" to default? You can restore the previous layout in 1 click.",
                                            slot.label(lang)
                                        )
                                    } else {
                                        format!(
                                            "Сбросить позицию «{}» к стандартной? Предыдущую раскладку можно будет вернуть в 1 клик.",
                                            slot.label(lang)
                                        )
                                    }
                                }
                            };
                            egui::Frame::new()
                                .fill(warn_fill)
                                .stroke(Stroke::new(1.0_f32, warn_stroke))
                                .corner_radius(CornerRadius::same(R_CONTROL))
                                .inner_margin(egui::Margin::symmetric(9, 7))
                                .show(ui, |ui| {
                                    let w = (inner_w - 18.0).max(150.0);
                                    ui.set_width(w);
                                    ui.label(
                                        RichText::new(warn_txt)
                                            .size(11.3)
                                            .color(palette.text),
                                    );
                                    ui.add_space(6.0);
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        let half_w = ((w - 6.0) * 0.5).max(60.0);
                                        if danger_button(
                                            ui,
                                            lang.t("Подтвердить", "Confirm"),
                                            Vec2::new(half_w, 26.0),
                                        )
                                        .clicked()
                                        {
                                            confirm_now = true;
                                        }
                                        if secondary_button(
                                            ui,
                                            lang.t("Отмена", "Cancel"),
                                            Vec2::new(half_w, 26.0),
                                        )
                                        .clicked()
                                        {
                                            cancel_now = true;
                                        }
                                    });
                                });
                        } else {
                            ui.with_layout(egui::Layout::top_down(egui::Align::Center), |ui| {
                                if has_undo {
                                    if secondary_button(
                                        ui,
                                        lang.t(
                                            "↩ Вернуть предыдущую раскладку",
                                            "↩ Restore Previous Layout",
                                        ),
                                        Vec2::new(inner_w, 28.0),
                                    )
                                    .clicked()
                                    {
                                        restore_now = true;
                                    }
                                    ui.add_space(6.0);
                                }
                                if custom_count > 0 {
                                    if danger_button(
                                        ui,
                                        lang.t("Сбросить все позиции", "Reset All Positions"),
                                        Vec2::new(inner_w, 28.0),
                                    )
                                    .clicked()
                                    {
                                        request_target = Some(PendingPositionReset::All);
                                    }
                                } else {
                                    ui.add_enabled_ui(false, |ui| {
                                        let _ = secondary_button(
                                            ui,
                                            lang.t(
                                                "Все позиции по умолчанию",
                                                "All Positions at Default",
                                            ),
                                            Vec2::new(inner_w, 28.0),
                                        );
                                    });
                                }
                            });
                        }
                    });
                if let Some(slot) = glass_slot {
                    ui.painter().set(
                        slot,
                        crate::ui_kit::glass_surface(ui, card.response.rect, f32::from(R_CARD)),
                    );
                }
            });

        if confirm_now {
            self.confirm_position_reset(ctx, lang);
        } else if cancel_now {
            self.cancel_position_reset();
            ctx.request_repaint();
        } else if restore_now {
            self.restore_previous_overlay_positions(ctx, lang);
        } else if let Some(target) = request_target {
            self.request_position_reset(target, lang);
            ctx.request_repaint();
        } else if !self.topbar_tools.reset_pos_just_opened {
            let popup_rect = area_resp.response.rect;
            let clicked_outside = ctx.input(|i| {
                i.pointer.any_pressed()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|p| !anchor.contains(p) && !popup_rect.contains(p))
            });
            if clicked_outside {
                self.topbar_tools.reset_pos_open = false;
                self.topbar_tools.pending_reset_confirm = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn feature_catalog_has_unique_ids_and_non_empty_bilingual_copy() {
        let mut ids = HashSet::new();
        for entry in FEATURE_CATALOG {
            assert!(ids.insert(entry.id), "duplicate feature id: {}", entry.id);
            assert!(!entry.title_ru.trim().is_empty(), "empty title_ru for {}", entry.id);
            assert!(!entry.title_en.trim().is_empty(), "empty title_en for {}", entry.id);
            assert!(!entry.subtitle_ru.trim().is_empty(), "empty subtitle_ru for {}", entry.id);
            assert!(!entry.subtitle_en.trim().is_empty(), "empty subtitle_en for {}", entry.id);
            assert!(!entry.category_ru.trim().is_empty(), "empty category_ru for {}", entry.id);
            assert!(!entry.category_en.trim().is_empty(), "empty category_en for {}", entry.id);
        }
    }

    #[test]
    fn search_features_handles_empty_bilingual_yo_and_multitoken_queries() {
        // Empty query returns curated quick-access items including Reset Positions & HUD Editor.
        let quick = search_features("", UiLang::Ru);
        assert!(quick.len() >= 6 && quick.len() <= 10);
        assert!(quick.iter().any(|e| e.target == FeatureTarget::OpenResetPositions));
        assert!(quick.iter().any(|e| e.target == FeatureTarget::ToggleHudEditor));

        // Russian queries rank the expected feature first.
        let reset_ru = search_features("сброс позиций", UiLang::Ru);
        assert_eq!(reset_ru.first().map(|e| e.id), Some("reset_positions"));

        let cross_ru = search_features("прицел", UiLang::Ru);
        assert_eq!(cross_ru.first().map(|e| e.id), Some("crosshair"));

        // `ё` <-> `е` normalization works seamlessly.
        let bars_ru = search_features("черные полосы", UiLang::Ru);
        assert!(bars_ru.iter().any(|e| e.id == "resolution"));
        let cheap_ru = search_features("дешевый престиж", UiLang::Ru);
        assert_eq!(cheap_ru.first().map(|e| e.id), Some("bloodweb"));

        // English queries work in BOTH EN and RU UI languages (bilingual search!).
        let reset_en = search_features("reset positions", UiLang::En);
        assert_eq!(reset_en.first().map(|e| e.id), Some("reset_positions"));
        let cross_en_in_ru = search_features("crosshair", UiLang::Ru);
        assert_eq!(cross_en_in_ru.first().map(|e| e.id), Some("crosshair"));
        let hex_ru_in_en = search_features("порчи", UiLang::En);
        assert_eq!(hex_ru_in_en.first().map(|e| e.id), Some("pablo_hex"));

        // Multi-token AND query narrows properly.
        let res_43 = search_features("4:3 растянутое", UiLang::Ru);
        assert_eq!(res_43.first().map(|e| e.id), Some("resolution"));
        let hotkeys = search_features("горячие клавиши", UiLang::Ru);
        assert_eq!(hotkeys.first().map(|e| e.id), Some("hotkeys"));

        // Non-matching query returns empty without panic.
        assert!(search_features("zzz_no_such_feature_999", UiLang::Ru).is_empty());
        assert!(search_features("   ", UiLang::En).len() == quick.len());
    }

    #[test]
    fn search_features_handles_wrong_keyboard_layout_ru_en_both_directions() {
        // EN layout typed while intending Russian:
        // "ghbwtk" == "прицел"
        let crosshair_en_as_ru = search_features("ghbwtk", UiLang::Ru);
        assert_eq!(
            crosshair_en_as_ru.first().map(|e| e.id),
            Some("crosshair"),
            "'ghbwtk' (wrong layout for 'прицел') must find crosshair first"
        );
        // "rfhnf" == "карта"
        let map_en_as_ru = search_features("rfhnf", UiLang::Ru);
        assert_eq!(map_en_as_ru.first().map(|e| e.id), Some("map_display"));
        // "[trc" == "хекс" (punctuation key '[' -> 'х')
        let hex_en_as_ru = search_features("[trc", UiLang::Ru);
        assert!(
            hex_en_as_ru.iter().any(|e| e.id == "pablo_hex"),
            "'[trc' (wrong layout for 'хекс') must find pablo_hex"
        );
        // ",byls" == "бинды" (punctuation key ',' -> 'б')
        let binds_en_as_ru = search_features(",byls", UiLang::Ru);
        assert_eq!(binds_en_as_ru.first().map(|e| e.id), Some("hotkeys"));
        // Mixed multi-token: "4:3 hfcnzyenjt" -> "4:3 растянутое"
        let mixed = search_features("4:3 hfcnzyenjt", UiLang::Ru);
        assert_eq!(mixed.first().map(|e| e.id), Some("resolution"));

        // RU layout typed while intending English:
        // "скщыырфшк" == "crosshair"
        let crosshair_ru_as_en = search_features("скщыырфшк", UiLang::En);
        assert_eq!(
            crosshair_ru_as_en.first().map(|e| e.id),
            Some("crosshair"),
            "'скщыырфшк' (wrong layout for 'crosshair') must find crosshair first"
        );
        // "идщщвцуи" == "bloodweb"
        let bw_ru_as_en = search_features("идщщвцуи", UiLang::En);
        assert_eq!(bw_ru_as_en.first().map(|e| e.id), Some("bloodweb"));
        // "ьфз" == "map"
        let map_ru_as_en = search_features("ьфз", UiLang::Ru);
        assert!(map_ru_as_en.iter().any(|e| e.id == "map_display"));
    }

    #[test]
    fn search_features_finds_functions_by_keybind_in_default_profile() {
        let f6_hits = search_features("F6", UiLang::Ru);
        assert_eq!(
            f6_hits.first().map(|e| e.id),
            Some("timer_1v1"),
            "searching 'F6' must rank 1v1 Timer first"
        );
        let ctrl_f5_hits = search_features("Ctrl+F5", UiLang::Ru);
        assert_eq!(
            ctrl_f5_hits.first().map(|e| e.id),
            Some("timer_1v1"),
            "searching 'Ctrl+F5' must find 1v1 Timer (Pause/Resume)"
        );
        let f10_hits = search_features("f10", UiLang::En);
        assert_eq!(
            f10_hits.first().map(|e| e.id),
            Some("crosshair"),
            "searching 'f10' must find Crosshair"
        );
    }

    #[test]
    fn search_features_with_config_reflects_rebound_hotkeys_wrong_layout_and_ot_timers() {
        let mut cfg = Config::default();
        cfg.ui_theme = UiTheme::Graphite;

        // Exact F6 -> 1v1 Timer first (with matched_hotkey metadata), DS (Ctrl+F6 / Alt+F6) also listed.
        let f6 = search_features_with_config("F6", UiLang::Ru, &cfg);
        assert_eq!(f6.first().map(|r| r.entry.id), Some("timer_1v1"));
        assert_eq!(
            f6[0].matched_hotkey.as_ref().map(|(c, _)| c.as_str()),
            Some("F6")
        );
        assert!(f6.iter().any(|r| r.entry.id == "ds"));

        // Exact Ctrl+F5 (and spaced/lowercase/wrong-layout variants) -> 1v1 Timer Pause/Resume.
        for q in ["Ctrl+F5", "ctrl + f5", "ctrl f5", "секд+а5"] {
            let res = search_features_with_config(q, UiLang::Ru, &cfg);
            assert_eq!(
                res.first().map(|r| r.entry.id),
                Some("timer_1v1"),
                "query {q:?} must find 1v1 Timer"
            );
            assert_eq!(
                res[0].matched_hotkey.as_ref().map(|(c, _)| c.as_str()),
                Some("Ctrl+F5")
            );
        }
        // Wrong layout single function key: "а6" -> "f6"
        let ru_f6 = search_features_with_config("а6", UiLang::Ru, &cfg);
        assert_eq!(ru_f6.first().map(|r| r.entry.id), Some("timer_1v1"));

        // Rebind Crosshair to Mouse4 and Map toggle to F6 (sharing F6 with 1v1 Timer!).
        cfg.hotkeys.insert("c_toggle".into(), "Mouse4".into());
        cfg.hotkeys.insert("map_toggle".into(), "F6".into());
        let m4 = search_features_with_config("mouse4", UiLang::En, &cfg);
        assert_eq!(m4.first().map(|r| r.entry.id), Some("crosshair"));
        assert_eq!(
            m4[0].matched_hotkey.as_ref().map(|(c, _)| c.as_str()),
            Some("Mouse4")
        );
        let shared_f6 = search_features_with_config("F6", UiLang::Ru, &cfg);
        let top_ids: Vec<&str> = shared_f6.iter().take(2).map(|r| r.entry.id).collect();
        assert!(
            top_ids.contains(&"timer_1v1") && top_ids.contains(&"map_display"),
            "shared F6 bind must surface both bound features at the top, got {top_ids:?}"
        );

        // Rebinding t_toggle away from F6 to F7 updates search immediately.
        cfg.hotkeys.insert("t_toggle".into(), "F7".into());
        let f7 = search_features_with_config("F7", UiLang::Ru, &cfg);
        assert_eq!(f7.first().map(|r| r.entry.id), Some("timer_1v1"));

        // OverlayTools event timer hotkey only matches under OverlayTools theme.
        cfg.ot_suite
            .event_timers
            .slot_mut(crate::overlay_tools::BuiltinEventTimerId::BorrowedTime)
            .hotkey = "Alt+1".into();
        assert!(
            !search_features_with_config("Alt+1", UiLang::En, &cfg)
                .iter()
                .any(|r| r.entry.id == "ot_event_timers"),
            "OT event timer binds must stay hidden outside OverlayTools theme"
        );
        cfg.ui_theme = UiTheme::OverlayTools;
        let ot_hit = search_features_with_config("Alt+1", UiLang::En, &cfg);
        assert_eq!(ot_hit.first().map(|r| r.entry.id), Some("ot_event_timers"));
        assert_eq!(
            ot_hit[0].matched_hotkey.as_ref().map(|(c, _)| c.as_str()),
            Some("Alt+1")
        );

        // Layout-aware generic text matcher works in both directions.
        assert!(search_text_matches_with_layout("The Blight (Мор)", "vjh"));
        assert!(search_text_matches_with_layout("The Blight (Мор)", "идшпре"));
        assert!(search_text_matches_with_layout("Прицел", "ghbwtk"));
        assert!(!search_text_matches_with_layout("Прицел", "zzz999"));

        // Duplicate binds on the SAME feature must BOTH appear (never silently dropped).
        let mut dup_cfg = Config::default();
        dup_cfg.ui_theme = UiTheme::OverlayTools;
        dup_cfg.hotkeys.insert("t_toggle".into(), "F6".into());
        dup_cfg.hotkeys.insert("t_pause".into(), "F6".into());
        let dup_hits = search_features_with_config("F6", UiLang::Ru, &dup_cfg);
        let timer_f6: Vec<&str> = dup_hits
            .iter()
            .filter(|r| r.entry.id == "timer_1v1")
            .filter_map(|r| r.matched_hotkey.as_ref().map(|(_, lbl)| lbl.as_str()))
            .collect();
        assert_eq!(
            timer_f6.len(),
            2,
            "both actions sharing F6 on 1v1 Timer must be listed, got {timer_f6:?}"
        );
        assert!(timer_f6.iter().any(|l| l.contains("Показать")));
        assert!(timer_f6.iter().any(|l| l.contains("Пауза")));

        // Partial query matching multiple binds on Streak emits crisp per-action rows (never concatenating 4 combos).
        let ctrl_alt = search_features_with_config("Ctrl+Alt", UiLang::Ru, &dup_cfg);
        let streak_hits: Vec<&str> = ctrl_alt
            .iter()
            .filter(|r| r.entry.id == "streak")
            .filter_map(|r| r.matched_hotkey.as_ref().map(|(c, _)| c.as_str()))
            .collect();
        assert_eq!(
            streak_hits.len(),
            4,
            "Ctrl+Alt must list all 4 Streak actions individually, got {streak_hits:?}"
        );
        assert!(
            streak_hits.iter().all(|c| !c.contains(" / ")),
            "each hotkey badge must stay a single combo without concatenation: {streak_hits:?}"
        );

        // Partial alias query: bind stored as "X1" matches partial "Mouse" via canonical Mouse4 name.
        dup_cfg.hotkeys.insert("c_toggle".into(), "X1".into());
        let mouse_partial = search_features_with_config("Mouse", UiLang::En, &dup_cfg);
        assert!(
            mouse_partial.iter().any(|r| r.entry.id == "crosshair"),
            "partial 'Mouse' query must match canonical Mouse4 alias stored as 'X1'"
        );
    }
}
