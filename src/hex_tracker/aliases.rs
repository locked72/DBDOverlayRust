use crate::config::UiLang;
use crate::map_overlay::fold;

/// Complete Hex perk catalog with official names/aliases across ALL Dead by Daylight languages:
/// EN (UK/US), RU, DE, FR, ES/ES-MX, IT, PT-BR, PL, TR, UK, JA, KO, ZH-Hans, ZH-Hant, TH.
/// Tuple: `(canonical_en, ru_display, localized_aliases)`.
pub(super) const HEX_PERKS_MULTI: &[(&str, &str, &[&str])] = &[
    (
        "Blood Favour",
        "Благоволение крови",
        &[
            "blood favor",
            // RU (official + community)
            "благоволение крови", "кровавая благосклонность", "милость крови",
            // DE, FR, ES, IT, PT, PL, TR, UK
            "blutgunst", "faveur de sang", "favor de sangre", "favore di sangue",
            "favor de sangue", "przychylnosc krwi", "kan lutfu", "прихильність крові",
            // JA, KO, ZH-Hans, ZH-Hant, TH
            "血の恩恵", "피의 은총", "鲜血恩惠", "鮮血恩惠", "ความโปรดปรานแห่งโลหิต",
        ],
    ),
    (
        "Crowd Control",
        "Контроль толпы",
        &[
            // RU
            "контроль толпы",
            // DE, FR, ES, IT, PT, PL, TR, UK
            "massenkontrolle", "controle des foules", "control de masas", "controllo della folla",
            "controle de multidao", "kontrola tlumu", "kalabalik kontrolu", "контроль натовпу",
            // JA, KO, ZH, TH
            "クラウドコントロール", "군중 통제", "群体控制", "群體控制", "ควบคุมฝูงชน",
        ],
    ),
    (
        "Devour Hope",
        "Пожирание надежды",
        &[
            // RU
            "пожирание надежды",
            // DE, FR, ES, IT, PT, PL, TR, UK
            "hoffnung verschlingen", "mangeur d espoir", "mangeur despoir", "devorador de esperanza",
            "divora speranza", "devorar esperanca", "pozeracz nadziei", "umut yutan", "пожирання надії",
            // JA, KO, ZH, TH
            "貪られる希望", "희망을 삼키는 자", "吞噬希望", "กลืนกินความหวัง",
        ],
    ),
    (
        "Eye for an Eye",
        "Око за око",
        &[
            // RU / UK
            "око за око", "глаз за глаз",
            // DE, FR, ES, IT, PT, PL, TR
            "auge um auge", "oeil pour oeil", "ojo por ojo", "occhio per occhio",
            "olho por olho", "oko za oko", "goze goz",
            // JA, KO, ZH
            "目には目を", "눈에는 눈", "以眼还眼", "以眼還眼",
        ],
    ),
    (
        "Face the Darkness",
        "Лик мрака",
        &[
            // RU (official + community)
            "лик мрака", "лицом к лицу с тьмой",
            // DE, FR, ES, IT, PT, PL, TR, UK
            "blick in die dunkelheit", "affronter les tenebres", "enfrentar la oscuridad",
            "affronta l oscurita", "affronta loscurita", "encarar a escuridao",
            "stawic czola ciemnosci", "karanlikla yuzles", "обличчям до темряви",
            // JA, KO, ZH, TH
            "闇との対面", "어둠과 마주하라", "直面黑暗", "เผชิญความมืด",
        ],
    ),
    (
        "Fortune's Fool",
        "Шут судьбы",
        &[
            "fortunes fool",
            // RU
            "шут судьбы", "баловень судьбы",
            // DE, FR, ES, IT, PT, PL, TR, UK
            "spielball des schicksals", "jouet du destin", "juguete del destino",
            "zimbello del destino", "tolo da fortuna", "igraszka losu", "kaderin oyuncagi",
            "блазень долі",
            // JA, KO, ZH
            "運命の愚者", "운명의 광대", "命运愚者", "命運愚者",
        ],
    ),
    (
        "Haunted Ground",
        "Проклятая земля",
        &[
            // RU
            "проклятая земля",
            // DE, FR, ES, IT, PT, PL, TR, UK
            "verwunschener boden", "terrain hante", "tierra embrujada", "terra stregata",
            "solo assombrado", "nawiedzona ziemia", "lanetli toprak", "проклята земля",
            // JA, KO, ZH, TH
            "霊障の地", "저주받은 땅", "闹鬼之地", "鬧鬼之地", "พื้นดินต้องสาป",
        ],
    ),
    (
        "Hive Mind",
        "Разум улья",
        &[
            // RU
            "разум улья", "коллективный разум",
            // DE, FR, ES, IT, PT, PL, TR, UK
            "schwarmbewusstsein", "esprit de la ruche", "mente colmena", "mente alveare",
            "mente coletiva", "umysl roju", "kovan zihni", "розум вулика",
            // JA, KO, ZH
            "ハイヴマインド", "군체 의식", "蜂巢思维", "蜂巢思維",
        ],
    ),
    (
        "Huntress Lullaby",
        "Колыбельная Охотницы",
        &[
            "huntress s lullaby", "huntresss lullaby",
            // RU
            "колыбельная охотницы",
            // DE, FR, ES, IT, PT, PL, TR, UK
            "wiegenlied der jagerin", "berceuse de la chasseuse", "cancion de cuna de la cazadora",
            "ninna nanna della cacciatrice", "cancao de ninar da cacadora", "kolysanka lowczyni",
            "avcinin ninnisi", "avci nin ninnisi", "колискова мисливиці",
            // JA, KO, ZH, TH
            "女狩人の子守唄", "사냥꾼의 자장가", "女猎手的摇篮曲", "女獵手的搖籃曲",
            "เพลงกล่อมเด็กของพรานหญิง",
        ],
    ),
    (
        "No One Escapes Death",
        "Никому не скрыться от смерти",
        &[
            "noed",
            // RU
            "никому не скрыться от смерти", "никто не избежит смерти",
            // DE, FR, ES, IT, PT, PL, TR, UK
            "niemand entrinnt dem tod", "personne n echappe a la mort", "personne nechappe a la mort",
            "nadie escapa de la muerte", "nessuno sfugge alla morte", "ninguem escapa da morte",
            "nikt nie ucieknie smierci", "kimse olumden kacamaz", "ніхто не втече від смерті",
            // JA, KO, ZH, TH
            "誰も死から逃れられない", "한 치 앞도 보이지 않는 죽음", "无人逃脱死亡", "無人逃脫死亡",
            "ไม่มีใครหนีความตายพ้น",
        ],
    ),
    (
        "Nothing but Misery",
        "Только отчаяние",
        &[
            // RU
            "только отчаяние", "одни страдания", "сплошные страдания",
            // DE, FR, ES, IT, PT, PL, TR
            "nichts als elend", "rien que la misere", "solo miseria", "nient altro che miseria",
            "nientaltro che miseria", "nada alem de miseria", "tylko nedza",
            "sefaletten baska bir sey yok",
            // JA, KO, ZH
            "苦悩のみ", "고통뿐", "唯有痛苦",
        ],
    ),
    (
        "Overture of Doom",
        "Увертюра рока",
        &[
            // RU
            "предвестие рока", "увертюра рока", "увертюра гибели",
            // DE, FR, ES, IT, PT, PL, TR
            "ouventure des untergangs", "ouvertuere des untergangs", "ouverture des untergangs",
            "ouverture du destin", "obertura de la perdicion", "ouverture del destino",
            "abertura da perdicao", "uwertura zaglady", "kiyamet uverturu",
            // JA, KO, ZH
            "破滅の序曲", "파멸의 서곡", "毁灭序曲", "毀滅序曲",
        ],
    ),
    (
        "Pentimento",
        "Пентименто",
        &[
            // RU / UK
            "пентименто", "пентіменто",
            // JA, KO, ZH, TH
            "ペンティメント", "펜티멘토", "余痕", "餘痕", "เพนติเมนโต",
        ],
    ),
    (
        "Plaything",
        "Игрушка",
        &[
            // RU / UK
            "игрушка", "іграшка",
            // DE, FR, ES, IT, PT, PL, TR
            "spielzeug", "jouet", "juguete", "giocattolo", "brinquedo", "zabawka", "oyuncak",
            // JA, KO, ZH, TH
            "玩具", "장난감", "玩物", "ของเล่น",
        ],
    ),
    (
        "Retribution",
        "Кара",
        &[
            // RU (official + community)
            "кара", "возмездие",
            // DE, FR, ES, IT, PT, PL, TR, UK
            "vergeltung", "chatiment", "retribucion", "castigo", "retribuicao", "odwet",
            "intikam", "відплата",
            // JA, KO, ZH, TH
            "報復", "응보", "惩戒", "懲戒", "การแก้แค้น",
        ],
    ),
    (
        "Ruin",
        "Погибель",
        &[
            // RU / UK
            "погибель", "руин", "руїна",
            // DE, FR, ES, IT, PT, PL, TR
            "ruine", "ruina", "rovina", "harabe",
            // JA, KO, ZH, TH
            "破滅", "파멸", "毁灭", "毀滅", "ความพินาศ",
        ],
    ),
    (
        "Scared to Death",
        "Смертельный испуг",
        &[
            // RU / UK
            "смертельный испуг", "испуган до смерти", "напуган до смерти", "смертельний переляк",
            // DE, FR, ES, IT, PT, PL, TR
            "zu tode erschrocken", "mort de peur", "muerto de miedo", "spaventato a morte",
            "morto de medo", "smiertelnie przerazony", "olumune korkmus",
            // JA, KO, ZH
            "死ぬほどの恐怖", "죽을 만큼의 공포", "吓死", "嚇死",
        ],
    ),
    (
        "The Third Seal",
        "Третья печать",
        &[
            "third seal", "the 3rd seal", "3rd seal",
            // RU / UK
            "третья печать", "третя печатка",
            // DE, FR, ES, IT, PT, PL, TR
            "das dritte siegel", "dritte siegel", "le troisieme sceau", "troisieme sceau",
            "el tercer sello", "tercer sello", "il terzo sigillo", "terzo sigillo",
            "o terceiro selo", "terceiro selo", "trzecia pieczec", "ucuncu muhur",
            // JA, KO, ZH, TH
            "第三の封印", "제3의 봉인", "第三封印", "ตราประทับที่สาม",
        ],
    ),
    (
        "Thrill of the Hunt",
        "Охотничий азарт",
        &[
            // RU / UK
            "охотничий азарт", "азарт охоты", "азарт полювання",
            // DE, FR, ES, IT, PT, PL, TR
            "nervenkitzel der jagd", "frisson de la chasse", "emocion de la caza",
            "brivido della caccia", "emocao da cacada", "dreszcz polowania", "av heyecani",
            // JA, KO, ZH, TH
            "狩りの興奮", "사냥의 전율", "猎杀快感", "獵殺快感", "ความตื่นเต้นแห่งการล่า",
        ],
    ),
    (
        "Two Can Play",
        "Игра для двоих",
        &[
            // RU / UK
            "игра для двоих", "гра для двох",
            // DE, FR, ES, IT, PT, PL, TR
            "zwei konnen spielen", "on peut jouer a deux", "dos pueden jugar", "gioco in due",
            "dois podem jogar", "w te gre moze grac dwoje", "iki kisi de oynayabilir",
            // JA, KO, ZH
            "二人で遊べる", "둘이서 하는 놀이", "以牙还牙", "以牙還牙",
        ],
    ),
    (
        "Under Your Thumb",
        "В твоей власти",
        &[
            // RU
            "в твоей власти", "под каблуком", "под твоей властью",
            // DE, FR, ES, IT, PT, PL, TR
            "unter deiner fuchtel", "sous ta coupe", "bajo tu control", "sotto il tuo controllo",
            "sob seu dominio", "pod twoim kciukiem", "emrin altinda",
            // JA, KO, ZH
            "意のままに", "손아귀 아래", "尽在掌握", "盡在掌握",
        ],
    ),
    (
        "Undying",
        "Не-смерть",
        &[
            // RU (official DBD RU is "Не-смерть" + common aliases)
            "не смерть", "несмерть", "неумирающий", "бессмертие",
            // DE, FR, ES, IT, PT, PL, TR, UK
            "unsterblich", "immortel", "inmortal", "immortale", "imortal", "niesmiertelny",
            "olumsuz", "безсмертний",
            // JA, KO, ZH, TH
            "不死", "불멸", "อมตะ",
        ],
    ),
    (
        "Wretched Fate",
        "Горькая участь",
        &[
            // RU (official DBD RU is "Горькая участь" + community alias)
            "горькая участь", "жалкая участь",
            // DE, FR, ES, IT, PT, PL, TR, UK
            "elendes schicksal", "sort miserable", "destino miserable", "destino infausto",
            "destino miseravel", "nedzny los", "sefil kader", "гірка доля",
            // JA, KO, ZH, TH
            "惨めな運命", "비참한 운명", "悲惨命运", "悲慘命運", "ชะตาอันน่าสังเวช",
        ],
    ),
];

/// Normalizes common OCR confusions (Cyrillic↔Latin homoglyphs, digits for letters, apostrophes).
fn hex_fold(text: &str) -> String {
    // Repair single-stroke `I`/`i` split by thin dissolve/AA artifacts into `!` or `|`
    // when sandwiched between two ASCII letters (`RU!N` -> `RUiN`, `UNDY|NG` -> `UNDYiNG`),
    // and strip apostrophes BEFORE folding so "Fortune's" == "Fortunes".
    let chars: Vec<char> = text.chars().collect();
    let mut cleaned = String::with_capacity(text.len());
    for (i, &c) in chars.iter().enumerate() {
        if matches!(c, '\'' | '’' | '‘' | '`') {
            continue;
        }
        if (c == '!' || c == '|')
            && i > 0
            && i + 1 < chars.len()
            && chars[i - 1].is_alphabetic()
            && chars[i + 1].is_alphabetic()
        {
            cleaned.push('i');
        } else {
            cleaned.push(c);
        }
    }
    fold(&cleaned)
}

/// Maps Cyrillic lookalikes onto Latin (for when RU WinRT OCR reads an English toast, e.g. `НЕХ: RUIN`).
fn cyrillic_to_latin_homoglyphs(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'а' => 'a',
            'в' | '8' => 'b',
            'с' => 'c',
            'е' | '3' => 'e',
            'н' => 'h',
            'и' => 'n',
            'к' => 'k',
            'м' => 'm',
            'о' | '0' => 'o',
            'р' => 'p',
            'т' => 't',
            'х' => 'x',
            'у' => 'y',
            '1' => 'i',
            '5' => 's',
            _ => c,
        })
        .collect()
}

/// Maps Latin lookalikes onto Cyrillic (for when EN WinRT OCR reads a Russian toast, e.g. `ПOРЧА`).
fn latin_to_cyrillic_homoglyphs(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'a' => 'а',
            'b' => 'в',
            'c' => 'с',
            'e' => 'е',
            'h' => 'н',
            'k' => 'к',
            'm' => 'м',
            'o' | '0' => 'о',
            'p' => 'р',
            't' => 'т',
            'x' => 'х',
            'y' => 'у',
            _ => c,
        })
        .collect()
}

pub(super) fn canonical_stored(en: &'static str) -> &'static str {
    if en == "Ruin" {
        "Погибель (Ruin)"
    } else {
        en
    }
}

pub(super) fn display_for_lang(stored: &str, lang: UiLang) -> String {
    let entry = HEX_PERKS_MULTI
        .iter()
        .find(|&&(en, _, _)| canonical_stored(en) == stored || en == stored);
    match (entry, lang) {
        (Some(&(en, ru, _)), UiLang::Ru) => format!("{ru} ({en})"),
        (Some(&(en, _, _)), UiLang::En) => format!("Hex: {en}"),
        (None, _) => stored.to_string(),
    }
}

fn levenshtein_small(a: &str, b: &str) -> usize {
    let av: Vec<char> = a.chars().collect();
    let bv: Vec<char> = b.chars().collect();
    if av.len().abs_diff(bv.len()) > 3 {
        return 99;
    }
    let mut prev: Vec<usize> = (0..=bv.len()).collect();
    let mut cur = vec![0usize; bv.len() + 1];
    for i in 1..=av.len() {
        cur[0] = i;
        for j in 1..=bv.len() {
            let cost = usize::from(av[i - 1] != bv[j - 1]);
            cur[j] = (cur[j - 1] + 1).min(prev[j] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[bv.len()]
}

fn is_hex_prefix_token(token: &str) -> bool {
    let k = hex_fold(token);
    if matches!(
        k.as_str(),
        "hex"
            | "порча"
            | "прокляття"
            | "fluch"
            | "sort"
            | "maleficio"
            | "maledizione"
            | "feitico"
            | "klatwa"
            | "efsun"
            | "呪術"
            | "주술"
            | "厄咒"
            | "คำสาป"
    ) {
        return true;
    }
    let lat = cyrillic_to_latin_homoglyphs(&k);
    if lat == "hex" {
        return true;
    }
    let cyr = latin_to_cyrillic_homoglyphs(&k);
    cyr == "порча" || (cyr.chars().count() == 5 && levenshtein_small(&cyr, "порча") <= 1)
}

pub(super) fn is_cursed(text: &str) -> bool {
    let k = hex_fold(text);
    if matches!(
        k.as_str(),
        "cursed"
            | "проклятие"
            | "проклят"
            | "проклята"
            | "прокляття"
            | "verflucht"
            | "maudit"
            | "maudite"
            | "maldito"
            | "maldita"
            | "maledetto"
            | "maledetta"
            | "amaldicoado"
            | "amaldicoada"
            | "przeklety"
            | "przekleta"
            | "lanetli"
            | "呪い"
            | "저주"
            | "诅咒"
            | "詛咒"
            | "ถูกสาป"
    ) {
        return true;
    }
    let lat = cyrillic_to_latin_homoglyphs(&k);
    let cyr = latin_to_cyrillic_homoglyphs(&k);
    if matches!(
        cyr.as_str(),
        "проклятие" | "проклят" | "проклята" | "прокляття"
    ) {
        return true;
    }
    // Exact "cursed" or leading-noise OCR like "iCURSED"/"SCURSED" (strictly rejects "CURED" from
    // Plague/Wesker/Nemesis HUD, "CURSE", "CAUSED", "CURVED"!).
    lat == "cursed"
        || (lat.chars().count() <= 8 && lat.contains("cursed"))
        || (lat.chars().count() == 6 && lat.starts_with("curs") && levenshtein_small(&lat, "cursed") <= 1)
}

/// Detects localized `EXPOSED` status headers (e.g. NOED, Devour Hope, Haunted Ground).
pub(super) fn is_exposed_header(text: &str) -> bool {
    let k = hex_fold(text);
    let lat = cyrillic_to_latin_homoglyphs(&k);
    let cyr = latin_to_cyrillic_homoglyphs(&k);
    let is_exp = |s: &str| {
        matches!(
            s,
            "exposed"
                | "уязвимость"
                | "gefahrdung"
                | "verletzlich"
                | "expose"
                | "expuesto"
                | "esposto"
                | "exposto"
                | "narazony"
                | "savunmasiz"
                | "無防備"
                | "약점 노출"
                | "危险"
                | "危險"
        )
    };
    if is_exp(&k) || is_exp(&lat) || is_exp(&cyr) {
        return true;
    }
    let lat_len = lat.chars().count();
    (lat_len <= 9 && lat.contains("exposed"))
        || (lat_len.abs_diff(7) <= 1 && levenshtein_small(&lat, "exposed") <= 1)
}

/// Secondary DBD status headers that frequently accompany Hex perk activation toasts
/// (e.g. NOED/Devour -> Exposed, Plaything -> Oblivious, Third Seal -> Blindness).
pub(crate) fn is_hex_status_header(text: &str) -> bool {
    if is_cursed(text) || is_exposed_header(text) {
        return true;
    }
    let k = hex_fold(text);
    let lat = cyrillic_to_latin_homoglyphs(&k);
    let cyr = latin_to_cyrillic_homoglyphs(&k);
    let is_hdr = |s: &str| {
        matches!(
            s,
            "oblivious"
                | "забывчивость"
                | "blindness"
                | "blinded"
                | "слепота"
                | "ahnungslos"
                | "blindheit"
                | "inconscient"
                | "aveuglement"
                | "inconsciente"
                | "ceguera"
                | "impreparato"
                | "cecita"
                | "alheio"
                | "cegueira"
                | "nieswiadomy"
                | "slepota"
                | "habersiz"
                | "korluk"
                | "忘却"
                | "目眩まし"
                | "인지 불가능"
                | "실명"
                | "浑然不觉"
                | "障目"
                | "渾然不覺"
        )
    };
    if is_hdr(&k) || is_hdr(&lat) || is_hdr(&cyr) {
        return true;
    }
    // Match leading/trailing OCR noise (`iOBLIVIOUS`) or 1-char typos (`BLlNDNESS`) on
    // English 9-char Hex status headers while staying far clear of `ESCAPED` / `BROKEN`.
    let lat_len = lat.chars().count();
    ["oblivious", "blindness"].iter().any(|&target| {
        let tlen = target.len();
        (lat_len <= tlen + 2 && lat.contains(target))
            || (lat_len.abs_diff(tlen) <= 1 && levenshtein_small(&lat, target) <= 1)
    })
}

/// Strips a leading localized Hex prefix (`"HEX: Ruin"`, `"ПОРЧА: Погибель"`, `"呪術：破滅"`, `"厄咒：毁灭"`, etc.).
fn strip_hex_prefix(text: &str) -> Option<&str> {
    let trimmed = text.trim();
    // Handle CJK/Thai prefixes without mandatory whitespace (`呪術：破滅`, `厄咒：毁灭`, `주술:파멸`, `คำสาป:...`).
    const INLINE_PREFIXES: &[&str] = &["呪術", "주술", "厄咒", "คำสาป"];
    for p in INLINE_PREFIXES {
        if let Some(rest) = trimmed.strip_prefix(p) {
            return Some(rest.trim_start_matches(|c: char| {
                matches!(c, ':' | ';' | '：' | '-' | '–' | '—' | '·' | '|' | '/') || c.is_whitespace()
            }));
        }
    }
    let sep = |c: char| matches!(c, ':' | ';' | '：' | '.' | '-' | '–' | '—' | '·' | '|' | '/') || c.is_whitespace();
    let idx = trimmed.find(sep).unwrap_or(trimmed.len());
    let (prefix, suffix) = trimmed.split_at(idx);
    if is_hex_prefix_token(prefix) {
        return Some(suffix.trim_start_matches(sep));
    }
    // Colon+space dropped by OCR (e.g. PaddleOCR's `"HEXRUIN"` / `"HEXUNDYING"` / `"ПОРЧАПОГИБЕЛЬ"`):
    // strip fused `"HEX"` / `"ПОРЧА"` ONLY when the alphabetic remainder resolves in the Hex catalog,
    // so ordinary words like `"hexagon"` never match.
    for (prefix_chars, target, is_cyr) in [(3usize, "hex", false), (5usize, "порча", true)] {
        let Some((split_byte, next_ch)) = trimmed.char_indices().nth(prefix_chars) else {
            continue;
        };
        if !next_ch.is_alphabetic() {
            continue;
        }
        let (head, rest) = trimmed.split_at(split_byte);
        let folded = hex_fold(head);
        let norm = if is_cyr {
            latin_to_cyrillic_homoglyphs(&folded)
        } else {
            cyrillic_to_latin_homoglyphs(&folded)
        };
        if norm == target && known_title_raw(rest.trim()).is_some() {
            return Some(rest.trim());
        }
    }
    None
}

/// Strips a punctuation-delimited 1-edit OCR corruption of `"HEX:"` (`"EX:"`, `"HFX:"`, `"HEK:"`,
/// `"H3X:"`, `"IEX:"`, `"MEX:"`, `"ЕХ:"`). Callers must require a full catalog `known_title` match
/// unless accompanied by a confirmed status header!
fn strip_fuzzy_hex_prefix(text: &str) -> Option<&str> {
    let trimmed = text.trim();
    let sep = |c: char| matches!(c, ':' | ';' | '：' | '.' | '-' | '–' | '—' | '·' | '|' | '/');
    let idx = trimmed.find(sep)?;
    let (prefix, suffix) = trimmed.split_at(idx);
    let lat = cyrillic_to_latin_homoglyphs(&hex_fold(prefix));
    let len = lat.chars().count();
    let is_fuzzy_hex = lat == "ex"
        || (len == 3 && levenshtein_small(&lat, "hex") <= 1)
        || (len == 4 && (lat.starts_with("hex") || lat.ends_with("hex")));
    if is_fuzzy_hex {
        Some(suffix.trim_start_matches(|c: char| sep(c) || c.is_whitespace()))
    } else {
        None
    }
}

/// Strips a whitespace-delimited fuzzy `"HEX"` prefix (`"NEX "`, `"HFX "`, `"IEX "`, `"NEXC "`,
/// `"HEXC "`) ONLY when accompanied by a confirmed status header (`CURSED`/`EXPOSED`/etc.).
fn strip_fuzzy_hex_prefix_ws(text: &str) -> Option<&str> {
    let trimmed = text.trim();
    let sep = |c: char| {
        matches!(c, ':' | ';' | '：' | '.' | '-' | '–' | '—' | '·' | '|' | '/') || c.is_whitespace()
    };
    let idx = trimmed.find(sep)?;
    let (prefix, suffix) = trimmed.split_at(idx);
    let lat = cyrillic_to_latin_homoglyphs(&hex_fold(prefix));
    let len = lat.chars().count();
    let is_fuzzy_hex = (len == 3
        && levenshtein_small(&lat, "hex") <= 1
        && (lat.ends_with('x') || lat.ends_with('k') || lat.starts_with("he")))
        || (len == 4
            && (lat.starts_with("hex")
                || lat.ends_with("hex")
                || (lat.starts_with("nex")
                    && matches!(lat.as_bytes().get(3), Some(b'c' | b'i' | b'l' | b'e' | b's')))));
    if is_fuzzy_hex {
        Some(suffix.trim_start_matches(sep))
    } else {
        None
    }
}

/// Strips either a normal Hex prefix OR a leading-letter-clipped `"EX:"` / `"ЕХ:"` / `"HFX:"` /
/// whitespace-delimited `"NEX "` / `"NEXC "` OCR artifact ONLY when accompanied by a confirmed
/// status header (`CURSED` / `EXPOSED` / `OBLIVIOUS` / `BLINDNESS`).
fn strip_hex_prefix_after_status(text: &str) -> Option<&str> {
    strip_hex_prefix(text)
        .or_else(|| strip_fuzzy_hex_prefix(text))
        .or_else(|| strip_fuzzy_hex_prefix_ws(text))
}

/// Matches a raw OCR text fragment against the 23-perk multi-language Hex catalog.
/// Supports exact match, apostrophe/diacritic folding, Cyrillic↔Latin homoglyphs,
/// trailing/leading perk-icon OCR artifacts (e.g. `"RUIN /"`), and 1–2 char Levenshtein typos.
pub(super) fn known_title(title: &str) -> Option<&'static str> {
    if let Some(found) = known_title_raw(title) {
        return Some(found);
    }
    if let Some(stripped) = strip_hex_prefix(title) {
        if !stripped.is_empty() && stripped != title.trim() {
            return known_title_raw(stripped);
        }
    }
    None
}

struct FoldedHexAlias {
    folded: String,
    padded: String,
    compact: String,
    char_len: usize,
    is_cjk: bool,
    canonical: &'static str,
}

fn folded_hex_aliases() -> &'static [FoldedHexAlias] {
    static CACHE: std::sync::OnceLock<Vec<FoldedHexAlias>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        let mut out = Vec::with_capacity(240);
        for &(en, ru, aliases) in HEX_PERKS_MULTI {
            let canonical = canonical_stored(en);
            for t in [en, ru].into_iter().chain(aliases.iter().copied()) {
                let folded = hex_fold(t);
                let char_len = folded.chars().count();
                if char_len < 2 {
                    continue;
                }
                let is_cjk = folded.chars().any(|c| {
                    !c.is_ascii()
                        && !('\u{0400}'..='\u{04FF}').contains(&c)
                        && !('\u{00C0}'..='\u{024F}').contains(&c)
                });
                let padded = format!(" {folded} ");
                let compact = folded.replace(' ', "");
                out.push(FoldedHexAlias {
                    folded,
                    padded,
                    compact,
                    char_len,
                    is_cjk,
                    canonical,
                });
            }
        }
        out
    })
}

fn known_title_raw(cleaned: &str) -> Option<&'static str> {
    let key = hex_fold(cleaned);
    if key.chars().count() < 2 {
        return None;
    }
    let key_lat = cyrillic_to_latin_homoglyphs(&key);
    let key_cyr = latin_to_cyrillic_homoglyphs(&key);
    let table = folded_hex_aliases();

    // Pass 1: Zero-allocation exact match across pre-folded canonical EN, RU, and localized aliases.
    for entry in table {
        if entry.folded == key || entry.folded == key_lat || entry.folded == key_cyr {
            return Some(entry.canonical);
        }
    }

    // Pass 2: Whole-phrase containment inside a noisy OCR line, space-merged long multi-word names
    // (e.g. `"HAUNTEDGROUNDi"`), OR tight fuzzy match on >= 5 char names.
    let key_padded = format!(" {key} ");
    let lat_padded = format!(" {key_lat} ");
    let cyr_padded = format!(" {key_cyr} ");
    let key_compact = key.replace(' ', "");
    let lat_compact = key_lat.replace(' ', "");
    let cyr_compact = key_cyr.replace(' ', "");
    // Trim an isolated trailing 1-char (or 2-char on >= 10-char titles) perk-diamond icon artifact
    // (`"no one escapes dfath o"` / `"no one escapes dfath iv"` -> `"no one escapes dfath"`).
    fn strip_tail_n(s: &str, max_tail: usize, min_head: usize) -> Option<&str> {
        let (head, tail) = s.rsplit_once(' ')?;
        let tl = tail.chars().count();
        (tl >= 1 && tl <= max_tail && head.chars().count() >= min_head).then_some(head)
    }
    let key_trim1 = strip_tail_n(&key, 1, 5);
    let lat_trim1 = strip_tail_n(&key_lat, 1, 5);
    let cyr_trim1 = strip_tail_n(&key_cyr, 1, 5);
    let key_trim2 = strip_tail_n(&key, 2, 10);
    let lat_trim2 = strip_tail_n(&key_lat, 2, 10);
    let cyr_trim2 = strip_tail_n(&key_cyr, 2, 10);
    let key_alnum = key.chars().filter(|c| c.is_alphanumeric()).count();
    // Reject Bloodpoint score events (`+10`, `+50`, `+300`, `+1000`) — no Hex perk in any
    // DBD language contains a standalone multi-digit number!
    if key
        .split_whitespace()
        .any(|w| w.len() >= 2 && w.chars().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    let mut best: Option<(usize, usize, &'static str)> = None; // (dist, neg_len, canonical)

    for entry in table {
        let compact_hit = !entry.is_cjk
            && entry.compact.chars().count() >= 8
            && (key_compact.contains(&entry.compact)
                || lat_compact.contains(&entry.compact)
                || cyr_compact.contains(&entry.compact));
        // Short 4-5 char aliases (e.g. RU "кара" / "ruin") only match with <= 2 extra noise chars,
        // rejecting multi-word score events like Pyramid Head's "КАРА ПРОКЛЯТЫХ +300" under Oblivious!
        let short_ok = entry.char_len > 5 || key_alnum.saturating_sub(entry.char_len) <= 2;
        if (entry.is_cjk && entry.char_len >= 2 && key.contains(&entry.folded))
            || (entry.char_len >= 4
                && short_ok
                && (key_padded.contains(&entry.padded)
                    || lat_padded.contains(&entry.padded)
                    || cyr_padded.contains(&entry.padded)))
            || compact_hit
        {
            let cand = (0usize, usize::MAX - entry.char_len, entry.canonical);
            if best.is_none_or(|b| cand < b) {
                best = Some(cand);
            }
            continue;
        }
        if entry.char_len >= 6 {
            let max_d = if entry.char_len >= 16 {
                3
            } else if entry.char_len >= 10 {
                2
            } else {
                1
            };
            let mut d = levenshtein_small(&key, &entry.folded)
                .min(levenshtein_small(&key_lat, &entry.folded))
                .min(levenshtein_small(&key_cyr, &entry.folded));
            if let Some(kt) = key_trim1 {
                d = d.min(levenshtein_small(kt, &entry.folded));
            }
            if let Some(lt) = lat_trim1 {
                d = d.min(levenshtein_small(lt, &entry.folded));
            }
            if let Some(ct) = cyr_trim1 {
                d = d.min(levenshtein_small(ct, &entry.folded));
            }
            if entry.char_len >= 12 {
                if let Some(kt) = key_trim2 {
                    d = d.min(levenshtein_small(kt, &entry.folded));
                }
                if let Some(lt) = lat_trim2 {
                    d = d.min(levenshtein_small(lt, &entry.folded));
                }
                if let Some(ct) = cyr_trim2 {
                    d = d.min(levenshtein_small(ct, &entry.folded));
                }
            }
            if !entry.is_cjk && entry.compact.chars().count() >= 14 {
                let dc = levenshtein_small(&key_compact, &entry.compact)
                    .min(levenshtein_small(&lat_compact, &entry.compact))
                    .min(levenshtein_small(&cyr_compact, &entry.compact));
                if dc <= 2 {
                    d = d.min(dc);
                }
            }
            if d <= max_d {
                let cand = (d, usize::MAX - entry.char_len, entry.canonical);
                if best.is_none_or(|b| cand < b) {
                    best = Some(cand);
                }
            }
        }
    }

    best.map(|(_, _, name)| name)
}

/// Unique prefix fallback ONLY when a line already has a confirmed `HEX:` / `ПОРЧА:` prefix
/// (and optional status header) but part of the right side of the Hex name was occluded by bright
/// corn/grass or the perk icon (e.g. `"HEX: PEN T"` -> `Pentimento`, `"HEX: HAUNTED $"` -> `Haunted Ground`).
/// Matches ONLY if `prefix` uniquely identifies 1 single perk out of all 23 Hex perks!
fn unique_hex_prefix_match_min(cleaned: &str, min_chars: usize) -> Option<&'static str> {
    let key = hex_fold(cleaned);
    let key_compact = key.replace(' ', "");
    if key_compact.chars().count() < min_chars {
        return None;
    }
    let lat_compact = cyrillic_to_latin_homoglyphs(&key).replace(' ', "");
    let cyr_compact = latin_to_cyrillic_homoglyphs(&key).replace(' ', "");
    let cands = [key_compact.as_str(), lat_compact.as_str(), cyr_compact.as_str()];
    let mut found: Option<&'static str> = None;
    for entry in folded_hex_aliases() {
        if entry.is_cjk {
            continue;
        }
        let entry_chars = entry.compact.chars().count();
        if entry_chars < min_chars.max(6) {
            continue;
        }
        // Check exact/tight prefix match across raw, Latin-homoglyph, and Cyrillic-homoglyph forms
        // (e.g. `"pent"` -> `"pentimento"`, `"благово"` -> `"благоволениекрови"`).
        let ok = cands.iter().any(|&cand| {
            let cand_chars = cand.chars().count();
            let prefix_len = cand_chars.min(entry_chars);
            if prefix_len < min_chars {
                return false;
            }
            let target_prefix: String = entry.compact.chars().take(prefix_len).collect();
            if prefix_len >= 5 {
                cand == target_prefix || levenshtein_small(cand, &target_prefix) <= 1
            } else {
                cand == target_prefix
            }
        });
        if ok {
            match found {
                None => found = Some(entry.canonical),
                Some(prev) if prev == entry.canonical => {}
                Some(_) => return None, // Ambiguous across >= 2 perks -> reject!
            }
        }
    }
    found
}

/// Context-gated fuzzy match for short 4–5 char Hex aliases (`"Ruin"`, `"Кара"`, `"Ruine"`, `"Ruina"`):
/// - Exact-length 1-substitution (`"HEX RLIN"`, `"NEXC RUIM"`, `"nex euin. S"`, `"CURSED"+"RWIN"`).
/// - Optional 1-char deletion (`allow_1_del == true`, strictly after a confirmed `HEX`/`ПОРЧА` prefix,
///   catching `"HEX RIN"`).
///
/// Strictly rejects common non-Hex words, multi-digit BP scores, and ambiguous matches.
fn known_short_hex_fuzzy(cleaned: &str, allow_1_del: bool) -> Option<&'static str> {
    let key = hex_fold(cleaned);
    let min_len = if allow_1_del { 3 } else { 4 };
    if key.chars().count() < min_len
        || key
            .split_whitespace()
            .any(|w| w.len() >= 2 && w.chars().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    let key_lat = cyrillic_to_latin_homoglyphs(&key);
    let key_cyr = latin_to_cyrillic_homoglyphs(&key);
    fn trim_tail1(s: &str, min_len: usize) -> Option<&str> {
        let (head, tail) = s.rsplit_once(' ')?;
        (tail.chars().count() == 1 && head.chars().count() >= min_len).then_some(head)
    }
    let cands: [Option<&str>; 6] = [
        Some(key.as_str()),
        Some(key_lat.as_str()),
        Some(key_cyr.as_str()),
        trim_tail1(&key, min_len),
        trim_tail1(&key_lat, min_len),
        trim_tail1(&key_cyr, min_len),
    ];
    let is_common_non_hex = |w: &str| {
        matches!(
            w,
            // Common 3-letter words (guard `allow_1_del`)
            "run" | "bar" | "car" | "far" | "war" | "bin" | "pin" | "sin" | "tin" | "win"
                | "fun" | "gun" | "sun" | "red" | "end" | "one" | "two" | "man" | "for"
                | "the" | "and" | "not" | "out" | "all" | "are" | "but" | "can" | "had"
                | "her" | "was" | "our" | "day" | "get" | "has" | "him" | "his" | "how"
                | "its" | "may" | "new" | "now" | "old" | "see" | "way" | "who" | "did"
                | "let" | "put" | "say" | "she" | "too" | "use" | "кар" | "ара"
                // Common 4-5 letter words & 1-edit neighbors of ruin/ruine/ruina/кара
                | "rain" | "rein" | "ruse" | "rune" | "runs" | "rues" | "quin" | "ruins"
                | "rhine" | "shine" | "brine" | "swine" | "twine" | "urine" | "reine"
                | "reina" | "china" | "burn" | "bone" | "boon" | "cure" | "pain" | "gain"
                | "main" | "iron" | "para" | "park" | "aura" | "rare" | "rule" | "ring"
                | "coin" | "join" | "open" | "turn" | "dark" | "dead" | "down" | "exit"
                | "gate" | "heal" | "hook" | "hunt" | "kill" | "luck" | "mark" | "mind"
                | "play" | "safe" | "save" | "seal" | "soul" | "time" | "trap" | "ward"
                | "work" | "noed" | "node" | "room" | "bold" | "jouer" | "joues" | "jouez"
                | "jouee"
                | "пара" | "тара" | "фара" | "шара" | "жара" | "зара" | "мара" | "сара"
                | "дара" | "нара" | "кора" | "кура" | "кира" | "каша" | "капа" | "каса"
                | "кама" | "кана" | "кафа" | "каба" | "када" | "карп" | "карт" | "карл"
                | "каре" | "кары" | "кару" | "кари"
        )
    };
    if cands.iter().flatten().any(|&cand| is_common_non_hex(cand)) {
        return None;
    }
    let mut found: Option<&'static str> = None;
    for entry in folded_hex_aliases() {
        if entry.is_cjk || !(4..=5).contains(&entry.char_len) || entry.folded == "noed" {
            continue;
        }
        let hit = cands.iter().flatten().any(|&cand| {
            let clen = cand.chars().count();
            let len_ok = clen == entry.char_len
                || (allow_1_del && clen + 1 == entry.char_len && clen >= 3);
            len_ok && levenshtein_small(cand, &entry.folded) == 1
        });
        if hit {
            match found {
                None => found = Some(entry.canonical),
                Some(prev) if prev == entry.canonical => {}
                Some(_) => return None,
            }
        }
    }
    found
}

fn unique_hex_prefix_match(cleaned: &str) -> Option<&'static str> {
    if let Some(hit) = unique_hex_prefix_match_min(cleaned, 4) {
        return Some(hit);
    }
    // Confirmed `HEX:`/`ПОРЧА:` multi-word title whose 2nd word was heavily garbled by OCR
    // (e.g. Built-in PaddleOCR `"HEX: CROWD CTTRO"` on snowy Ormond at 76.500s): if the intact
    // first word (>= 5 chars) uniquely identifies ONE multi-word Hex alias, resolve it cleanly!
    let key = hex_fold(cleaned);
    let (first_word, rest) = key.split_once(' ')?;
    if first_word.chars().count() < 5 || rest.chars().filter(|c| c.is_alphanumeric()).count() < 3 {
        return None;
    }
    let prefix = format!("{first_word} ");
    let prefix_lat = format!("{} ", cyrillic_to_latin_homoglyphs(first_word));
    let prefix_cyr = format!("{} ", latin_to_cyrillic_homoglyphs(first_word));
    let mut found: Option<&'static str> = None;
    for entry in folded_hex_aliases() {
        if entry.is_cjk {
            continue;
        }
        if entry.folded.starts_with(&prefix)
            || entry.folded.starts_with(&prefix_lat)
            || entry.folded.starts_with(&prefix_cyr)
        {
            match found {
                None => found = Some(entry.canonical),
                Some(prev) if prev == entry.canonical => {}
                Some(_) => return None,
            }
        }
    }
    found
}

pub(super) fn parse_reveal(line: &str, next: Option<&str>) -> Option<&'static str> {
    let punct_sep = |c: char| matches!(c, ':' | ';' | '：' | '-' | '–' | '—' | '·' | '|');
    let separator = |c: char| punct_sep(c) || c.is_whitespace();
    let line = line.trim();
    if line.is_empty() {
        return None;
    }

    // Check full-line / punctuation-delimited status headers before whitespace split so
    // multi-word headers (Korean "약점 노출", "인지 불가능") remain reachable!
    let (has_status, title) = if is_hex_status_header(line) {
        (true, "")
    } else if let Some(idx) = line.find(punct_sep) {
        let (st, rest) = line.split_at(idx);
        if is_hex_status_header(st) {
            (true, rest.trim_start_matches(separator))
        } else {
            let (status, rest) = line.split_at(line.find(separator).unwrap_or(line.len()));
            let hs = is_hex_status_header(status);
            (hs, if hs { rest.trim_start_matches(separator) } else { line })
        }
    } else {
        let (status, rest) = line.split_at(line.find(separator).unwrap_or(line.len()));
        let hs = is_hex_status_header(status);
        (hs, if hs { rest.trim_start_matches(separator) } else { line })
    };

    let stripped = strip_hex_prefix(title);
    let fuzzy_stripped = stripped.is_none().then(|| strip_fuzzy_hex_prefix(title)).flatten();
    let has_prefix = stripped.is_some();
    let has_fuzzy_prefix = fuzzy_stripped.is_some();
    if !has_status && !has_prefix && !has_fuzzy_prefix {
        return None;
    }

    let name = stripped.or(fuzzy_stripped).unwrap_or(title).trim();
    if !name.is_empty() {
        // 1. Direct match on the remainder of this line (handles `"HEX: RUIN"`, `"HFX: NO ONE ESCAPES DEATH"`, `"Порча: Погибель"`).
        if let Some(found) = known_title(name) {
            return Some(found);
        }
        // 2. Wrapped 2-line Hex title (e.g. `"ПОРЧА: НИКОМУ НЕ"` + `"СКРЫТЬСЯ ОТ СМЕРТИ"`).
        if let Some(n) = next {
            let combined = format!("{name} {}", n.trim());
            if let Some(found) = known_title(&combined) {
                return Some(found);
            }
        }
        if has_prefix || (has_status && has_fuzzy_prefix) {
            if let Some(found) = known_short_hex_fuzzy(name, has_prefix) {
                return Some(found);
            }
            if let Some(found) = unique_hex_prefix_match(name) {
                return Some(found);
            }
        }
    }
    // 3. Two-line toast (`"CURSED"` + `"HEX: RUIN"`, `"EXPOSED"` + `"ЕХ: HAUNTEDGROUNDi."`, `"ПОРЧА:"` + `"Игрушка"`).
    if let Some(n) = next {
        let next_exact_prefix = strip_hex_prefix(n);
        let next_prefixed = if has_status {
            next_exact_prefix.or_else(|| strip_hex_prefix_after_status(n))
        } else {
            next_exact_prefix
        };
        let next_clean = next_prefixed.unwrap_or(n).trim();
        if let Some(found) = known_title(next_clean) {
            return Some(found);
        }
        if next_prefixed.is_some() {
            if let Some(found) = known_short_hex_fuzzy(next_clean, next_exact_prefix.is_some()) {
                return Some(found);
            }
            if let Some(found) = unique_hex_prefix_match(next_clean) {
                return Some(found);
            }
        } else if has_status {
            if is_cursed(line) {
                if let Some(found) = known_short_hex_fuzzy(next_clean, false) {
                    return Some(found);
                }
            }
            if let Some(found) = unique_hex_prefix_match_min(next_clean, 8) {
                return Some(found);
            }
        }
    }
    None
}

pub fn canonical_hex_name(raw: &str) -> Option<&'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    for &(en, _, _) in HEX_PERKS_MULTI {
        let stored = canonical_stored(en);
        if stored.eq_ignore_ascii_case(trimmed) || en.eq_ignore_ascii_case(trimmed) {
            return Some(stored);
        }
    }
    known_title(trimmed)
}

pub(super) fn adjacent_ocr_line(line: &crate::vision::OcrLine, next: &crate::vision::OcrLine) -> bool {
    let (x1, y1, x2, y2) = line.bounds;
    let (nx1, ny1, nx2, ny2) = next.bounds;
    let height = (y2 - y1).max(ny2 - ny1).max(1.0);
    let mid1 = (x1 + x2) * 0.5;
    let mid2 = (nx1 + nx2) * 0.5;
    // DBD right-aligns `CURSED`/`EXPOSED` above the perk diamond icon, so the subtitle text ends
    // ~35–42px (~3.2–4.0× header height) left of `x2` even when it belongs to the same toast.
    let right_aligned_with_perk_icon =
        nx2 <= x2 + height * 1.5 && x2 - nx2 <= height * 5.5 && nx2 >= x1 - height * 2.0;
    ny1 > y1
        && ny1 - y2 <= height * 2.8
        && ((x1 - nx1).abs() <= height * 3.0
            || (x2 - nx2).abs() <= height * 3.0
            || (mid1 - mid2).abs() <= height * 3.0
            || right_aligned_with_perk_icon)
}

pub(super) fn find_next_adjacent_idx(
    page: &[crate::vision::OcrLine],
    idx: usize,
) -> Option<usize> {
    let cur = &page[idx];
    page.iter()
        .enumerate()
        .filter(|&(j, cand)| j != idx && adjacent_ocr_line(cur, cand))
        .min_by(|(_, a), (_, b)| a.bounds.1.total_cmp(&b.bounds.1))
        .map(|(j, _)| j)
}

pub(super) struct SameRowCluster<'a> {
    pub joined: String,
    pub filtered: Option<String>,
    pub boxes: Vec<&'a str>,
    pub has_bp_plus: bool,
}

fn is_stray_digit_box(t: &str) -> bool {
    !t.is_empty()
        && !t.starts_with('+')
        && t.chars().any(|c| c.is_ascii_digit())
        && !t.chars().any(|c| c.is_alphabetic())
}

fn contains_bp_plus_digits(s: &str) -> bool {
    let bytes = s.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'+'
            && s[i + 1..]
                .trim_start()
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit())
        {
            return true;
        }
    }
    false
}

/// Joins horizontally contiguous OCR boxes on the same visual row as `anchor_idx` (excluding
/// `skip_idx`). Keeps the joined row, a stray-digit-stripped variant (catching `"11"`, `"11."`,
/// `"[11]"` icon artifacts), individual boxes longest-first, and a `+NNN` Bloodpoint guard
/// (covering `"+300"`, embedded `"ПРОКЛЯТЫХ +300"`, and split `["+", "300"]`).
pub(super) fn join_same_row_variants<'a>(
    page: &'a [crate::vision::OcrLine],
    anchor_idx: usize,
    skip_idx: usize,
) -> SameRowCluster<'a> {
    let anchor = &page[anchor_idx];
    let (ay1, ay2) = (anchor.bounds.1, anchor.bounds.3);
    let ah = (ay2 - ay1).max(1.0);
    let mut row_items: Vec<(usize, f32, f32, &'a str)> = Vec::new();
    for (k, cand) in page.iter().enumerate() {
        if k == skip_idx {
            continue;
        }
        let (cy1, cy2) = (cand.bounds.1, cand.bounds.3);
        let ch = (cy2 - cy1).max(1.0);
        let overlap = (ay2.min(cy2) - ay1.max(cy1)).max(0.0);
        if overlap >= ah.min(ch) * 0.45 {
            row_items.push((k, cand.bounds.0, cand.bounds.2, cand.text.trim()));
        }
    }
    if row_items.len() <= 1 {
        let t = anchor.text.trim();
        let has_bp_plus = contains_bp_plus_digits(t);
        return SameRowCluster {
            joined: t.to_string(),
            filtered: None,
            boxes: if t.is_empty() { Vec::new() } else { vec![t] },
            has_bp_plus,
        };
    }
    row_items.sort_by(|a, b| a.1.total_cmp(&b.1));
    let Some(pos) = row_items.iter().position(|&(k, _, _, _)| k == anchor_idx) else {
        let t = anchor.text.trim();
        let has_bp_plus = contains_bp_plus_digits(t);
        return SameRowCluster {
            joined: t.to_string(),
            filtered: None,
            boxes: if t.is_empty() { Vec::new() } else { vec![t] },
            has_bp_plus,
        };
    };
    let max_gap = ah.max(10.0) * 5.0;
    let mut lo = pos;
    while lo > 0 && row_items[lo].1 - row_items[lo - 1].2 <= max_gap {
        lo -= 1;
    }
    let mut hi = pos;
    while hi + 1 < row_items.len() && row_items[hi + 1].1 - row_items[hi].2 <= max_gap {
        hi += 1;
    }
    let cluster = &row_items[lo..=hi];
    let mut joined = String::new();
    let mut has_bp_plus = false;
    let mut has_stray_digits = false;
    let mut boxes: Vec<&'a str> = Vec::with_capacity(cluster.len());
    for &(_, _, _, t) in cluster {
        if t.is_empty() {
            continue;
        }
        if contains_bp_plus_digits(t) {
            has_bp_plus = true;
        }
        if is_stray_digit_box(t) {
            has_stray_digits = true;
        }
        boxes.push(t);
        if !joined.is_empty() {
            joined.push(' ');
        }
        joined.push_str(t);
    }
    if contains_bp_plus_digits(&joined) {
        has_bp_plus = true;
    }
    // Try longest individual box first so a tiny stray icon box with a slightly smaller `y1`
    // never shadows the real Hex subtitle box!
    boxes.sort_by_key(|b| std::cmp::Reverse(b.chars().count()));
    let filtered = if cluster.len() > 1 && has_stray_digits && !has_bp_plus {
        let mut clean = String::new();
        for &(_, _, _, t) in cluster {
            if t.is_empty() || is_stray_digit_box(t) {
                continue;
            }
            if !clean.is_empty() {
                clean.push(' ');
            }
            clean.push_str(t);
        }
        (!clean.is_empty() && clean != joined).then_some(clean)
    } else {
        None
    };
    SameRowCluster {
        joined,
        filtered,
        boxes,
        has_bp_plus,
    }
}

/// Shared Hex reveal resolver used by BOTH `HexTracker` and Stage 2 `detector` so they agree 100%:
/// tries the joined same-row cluster, stray-digit-stripped cluster, individual cluster boxes
/// (when no `+NNN` Bloodpoint score box shares the row), and 3-line wrapped subtitles below a status header.
pub(super) fn resolve_ocr_line_reveal(
    page: &[crate::vision::OcrLine],
    idx: usize,
) -> Option<&'static str> {
    let line = &page[idx];
    let next_idx = find_next_adjacent_idx(page, idx);
    let next_row = next_idx.map(|j| join_same_row_variants(page, j, idx));

    if let Some(found) = parse_reveal(&line.text, next_row.as_ref().map(|r| r.joined.as_str())) {
        return Some(found);
    }
    if let Some(row) = &next_row {
        if !row.has_bp_plus {
            if let Some(clean) = row.filtered.as_deref() {
                if let Some(found) = parse_reveal(&line.text, Some(clean)) {
                    return Some(found);
                }
            }
            for (bi, &box_txt) in row.boxes.iter().enumerate() {
                if box_txt != row.joined && row.filtered.as_deref() != Some(box_txt) {
                    // Never peel an unprefixed short 4-5 char word (e.g. `"КАРА"` out of split
                    // `"КАРА"` | `"ПРОКЛЯТЫХ"`) when another box on the same horizontal row holds
                    // a real multi-letter word (>= 4 alphabetic chars), preserving `short_ok`!
                    let has_prefix = strip_hex_prefix(box_txt).is_some()
                        || strip_hex_prefix_after_status(box_txt).is_some();
                    let short_unprefixed =
                        !has_prefix && hex_fold(box_txt).chars().count() <= 5;
                    let sibling_word = short_unprefixed
                        && row.boxes.iter().enumerate().any(|(oj, &other)| {
                            oj != bi
                                && other.chars().filter(|c| c.is_alphabetic()).count() >= 4
                        });
                    if sibling_word {
                        continue;
                    }
                    if let Some(found) = parse_reveal(&line.text, Some(box_txt)) {
                        return Some(found);
                    }
                }
            }
        }
    }
    // 3-line wrapped subtitle below a status header (e.g. `EXPOSED` + `NO ONE ESCAPES` + `DEATH`).
    if is_hex_status_header(&line.text) {
        let ni = next_idx?;
        let n2i = find_next_adjacent_idx(page, ni)?;
        let row1_cluster = next_row.as_ref()?;
        let row2_cluster = join_same_row_variants(page, n2i, ni);
        let row1 = row1_cluster
            .filtered
            .as_deref()
            .unwrap_or(row1_cluster.joined.as_str());
        let row2 = row2_cluster
            .filtered
            .as_deref()
            .unwrap_or(row2_cluster.joined.as_str());
        let combined = format!("{row1} {row2}");
        if let Some(found) = parse_reveal(&line.text, Some(&combined)) {
            return Some(found);
        }
        if !row1_cluster.has_bp_plus && !row2_cluster.has_bp_plus {
            let b1 = row1_cluster.boxes.first().copied().unwrap_or(page[ni].text.trim());
            let b2 = row2_cluster.boxes.first().copied().unwrap_or(page[n2i].text.trim());
            let combined_primary = format!("{b1} {b2}");
            if combined_primary != combined {
                if let Some(found) = parse_reveal(&line.text, Some(&combined_primary)) {
                    return Some(found);
                }
            }
        }
    }
    None
}

