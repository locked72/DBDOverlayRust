use crate::capture::Frame;

pub(super) fn tab_map_lines(lines: &[String]) -> Vec<String> {
    let mut lines: Vec<_> = lines.iter().map(|line| fold(line)).filter(|line| !line.is_empty()).collect();
    let wrapped: Vec<_> = lines.windows(2).map(|pair| format!("{} {}", pair[0], pair[1])).collect();
    lines.extend(wrapped);
    lines
}

fn strip_variation_suffix(s: &str) -> &str {
    for suf in [" iii", " iv", " ii", " i", " v", " 1", " 2", " 3", " 4", " 5"] {
        if let Some(base) = s.strip_suffix(suf) {
            if !base.is_empty() {
                return base;
            }
        }
    }
    s
}

#[derive(Debug, Clone)]
pub(super) struct FoldedMapName {
    pub folded: String,
    pub no_the: String,
    pub padded: String,
    pub compact: String,
    pub compact_no_the: String,
    pub nchars: usize,
    pub no_the_chars: usize,
    pub compact_chars: usize,
    pub is_ambiguous_game: bool,
}

#[derive(Debug, Clone)]
pub(super) struct FoldedRealm {
    pub no_the: String,
    pub compact_no_the: String,
    pub nchars: usize,
    pub word_count: usize,
}

pub(super) fn fold_map_name(raw: &str) -> FoldedMapName {
    let folded = fold(raw);
    let no_the = folded.strip_prefix("the ").unwrap_or(&folded).to_string();
    let padded = format!(" {folded} ");
    let compact = folded.replace(' ', "");
    let compact_no_the = no_the.replace(' ', "");
    let nchars = folded.chars().count();
    let no_the_chars = no_the.chars().count();
    let compact_chars = compact.chars().count();
    let is_ambiguous_game = matches!(
        folded.as_str(),
        "игра" | "the game" | "le jeu" | "das spiel" | "el juego"
    );
    FoldedMapName {
        folded,
        no_the,
        padded,
        compact,
        compact_no_the,
        nchars,
        no_the_chars,
        compact_chars,
        is_ambiguous_game,
    }
}

pub(super) fn fold_realm(raw: &str) -> FoldedRealm {
    let folded = fold(raw);
    let no_the = folded.strip_prefix("the ").unwrap_or(&folded).to_string();
    let compact_no_the = no_the.replace(' ', "");
    let nchars = no_the.chars().count();
    let word_count = no_the.split_whitespace().count();
    FoldedRealm {
        no_the,
        compact_no_the,
        nchars,
        word_count,
    }
}

pub(super) fn split_tab_realm_and_title_pre(line: &str, realm: &FoldedRealm) -> Option<(String, usize)> {
    let line = line.strip_prefix("the ").unwrap_or(line);
    if let Some(rest) = line.strip_prefix(realm.no_the.as_str()).and_then(|r| r.strip_prefix(' ')) {
        if !rest.is_empty() {
            return Some((rest.to_string(), 0));
        }
    }
    if realm.word_count == 0 {
        return None;
    }
    let lwords: Vec<&str> = line.split_whitespace().collect();
    if lwords.len() < 2 {
        return None;
    }
    let max_realm_d = if realm.nchars >= 6 { (realm.nchars / 6).clamp(1, 2) } else { 0 };
    let min_span = realm.word_count.saturating_sub(1).max(1);
    let max_span = realm.word_count + 1;
    let mut best: Option<(usize, usize, usize, usize)> = None; // (cost, span_diff, title_word_start, unused)
    let mut cand_realm = String::new();
    let mut cand_compact = String::new();
    for start in 0..=1 {
        if start == 1 && lwords[0].chars().count() > 2 {
            continue;
        }
        let rstart = if start == 1 && lwords.get(1) == Some(&"the") { 2 } else { start };
        for span in min_span..=max_span {
            if lwords.len() <= rstart + span {
                continue;
            }
            cand_realm.clear();
            cand_compact.clear();
            for (idx, w) in lwords[rstart..rstart + span].iter().enumerate() {
                if idx > 0 {
                    cand_realm.push(' ');
                }
                cand_realm.push_str(w);
                cand_compact.push_str(w);
            }
            let dist = if cand_realm == realm.no_the || cand_compact == realm.compact_no_the {
                Some(start)
            } else if max_realm_d > 0 {
                let d1 = levenshtein_bounded(&cand_realm, &realm.no_the, max_realm_d);
                let d2 = levenshtein_bounded(&cand_compact, &realm.compact_no_the, max_realm_d);
                let d = d1.min(d2);
                (d <= max_realm_d).then_some(d + start)
            } else {
                None
            };
            if let Some(cost) = dist {
                let span_diff = span.abs_diff(realm.word_count);
                if best.is_none_or(|(bc, bs, _, _)| (cost, span_diff) < (bc, bs)) {
                    best = Some((cost, span_diff, rstart + span, 0));
                }
            }
        }
    }
    best.map(|(cost, _, title_start, _)| (lwords[title_start..].join(" "), cost))
}

pub(super) fn directions_compatible(title: &str, name: &str) -> bool {
    const PAIRS: &[(&str, &str)] = &[
        ("east", "west"),
        ("восточное", "западное"),
        ("este", "oeste"),
        ("ost", "west"),
        ("ostflugel", "westflugel"),
        ("est", "ouest"),
    ];
    let has_word = |hay: &str, w: &str| hay.split_whitespace().any(|tok| tok == w);
    for &(a, b) in PAIRS {
        let name_a = has_word(name, a);
        let name_b = has_word(name, b);
        if name_a && !has_word(title, a) {
            return false;
        }
        if name_b && !has_word(title, b) {
            return false;
        }
        if has_word(title, a) && name_b {
            return false;
        }
        if has_word(title, b) && name_a {
            return false;
        }
    }
    true
}

pub(super) fn tab_map_title_pre(
    line: &str,
    realm: &FoldedRealm,
    names: &[FoldedMapName],
) -> Option<(String, usize)> {
    let (title, realm_dist) = split_tab_realm_and_title_pre(line, realm)?;
    let title_base = strip_variation_suffix(&title);
    let title_no_the = title_base.strip_prefix("the ").unwrap_or(title_base);
    let title_no_the_chars = title_no_the.chars().count();
    let title_compact_no_the = title_no_the.replace(' ', "");

    let mut best: Option<(usize, usize)> = None; // (name_idx, dist)
    for (idx, name) in names.iter().enumerate() {
        let cand_dist = if title == name.folded
            || title_base == name.folded
            || title_no_the == name.no_the
            || (!title_compact_no_the.is_empty() && title_compact_no_the == name.compact_no_the)
        {
            Some(realm_dist)
        } else {
            let anchor = match (realm.no_the.as_str(), name.folded.as_str()) {
                ("silent hill", "midwich elementary school") => Some("midwich"),
                ("сайлент хилл", "начальная школа мидвича") => Some("мидвича"),
                _ => None,
            };
            if anchor.is_some_and(|a| {
                title_base.split_whitespace().any(|word| word == a)
                    && (name.folded.strip_prefix(title_base).is_some_and(|rest| rest.starts_with(' '))
                        || name.folded.strip_suffix(title_base).is_some_and(|rest| rest.ends_with(' '))
                        || levenshtein_bounded(title_base, &name.folded, 3) <= 3)
            }) {
                Some(realm_dist + 1 + levenshtein_bounded(title_base, &name.folded, 3).min(3))
            } else if name.no_the_chars >= 6
                && title_no_the_chars >= 5
                && directions_compatible(title_no_the, &name.no_the)
            {
                let max_d = (name.no_the_chars / 6).clamp(1, 2);
                let d1 = levenshtein_bounded(title_no_the, &name.no_the, max_d);
                let d2 = levenshtein_bounded(&title_compact_no_the, &name.compact_no_the, max_d);
                let d = d1.min(d2);
                (d <= max_d).then_some(realm_dist + d)
            } else {
                None
            }
        };
        if let Some(d) = cand_dist {
            if best.is_none_or(|(_, bd)| d < bd) {
                best = Some((idx, d));
            }
        }
    }
    best.map(|(idx, d)| (names[idx].folded.clone(), d))
}

#[cfg(test)]
pub(super) fn split_tab_realm_and_title(line: &str, realm: &str) -> Option<(String, usize)> {
    split_tab_realm_and_title_pre(line, &fold_realm(realm))
}

/// Keep both lines of the intro in the fallback so either can identify Midwich.
pub fn dim_map_intro_frame(frame: &Frame) -> Frame {
    let (w, h) = (frame.width as i32, frame.height as i32);
    if w < 300 || h < 100 {
        return Frame::empty();
    }
    boost_map_text(&frame.crop(w * 3 / 100, h * 43 / 100, w * 87 / 100, h * 42 / 100))
}

pub fn map_intro_region(width: i32, height: i32) -> (i32, i32, i32, i32) {
    (0, height * 66 / 100, width * 56 / 100, height * 32 / 100)
}

/// Cheap probe for bright text near the title baseline (widened chroma for ReShade LUT resilience).
/// The OCR dictionary still decides whether the pixels name a real map.
pub fn may_contain_intro_title(frame: &Frame) -> bool {
    if !frame.is_valid() {
        return false;
    }
    let (width, height) = (frame.width, frame.height);
    let step = (height / 175).max(1) as usize;
    // Express `needed` in sampled columns so 1440p/4K (step=2/3) keep the same ~0.8% row
    // threshold as 1080p instead of requiring 2-3x more unstrided bright pixels!
    let needed = ((width / step as u32) / 125).max(4);
    (height * 42 / 100..height * 78 / 100).step_by(step).filter(|&y| {
        (width * 3 / 100..width * 87 / 100).step_by(step).filter(|&x| {
            let (b, g, r) = frame.pixel_bgr(x, y);
            let low = b.min(g).min(r);
            let hi = b.max(g).max(r);
            (low >= 138 && hi - low <= 78) || (hi >= 185 && hi - low <= 92)
        }).take(needed as usize).count() >= needed as usize
    }).take(3).count() == 3
}

pub fn tab_map_footer_frame(frame: &Frame) -> Frame {
    let (w, h) = (frame.width as i32, frame.height as i32);
    // Covers 70%..105% DBD UI scale (footer rises toward ~71% height at 70% scale)
    // and wide localized realm+map banners (Russian/German/French).
    let crop = frame.crop(w * 10 / 100, h * 68 / 100, w * 80 / 100, h * 26 / 100);
    // Clamp 4K widths (`3072px` exceeds WinRT `OcrEngine::MaxImageDimension` on some builds)
    // to `<= 1920px` while keeping 1080p/1440p zero-copy!
    if crop.width > 1920 {
        let new_h = ((crop.height as u64 * 1920) / crop.width as u64).max(1) as u32;
        crate::vision::resize_bgra(&crop, 1920, new_h)
    } else {
        crop
    }
}

pub fn boost_map_text(frame: &Frame) -> Frame {
    let mut pixels = frame.contiguous_bgra().into_owned();
    let mut hist = [0u32; 256];
    let total = pixels.len() / 4;
    for pixel in pixels.chunks_exact(4) {
        let mean = ((u16::from(pixel[0]) + u16::from(pixel[1]) + u16::from(pixel[2])) / 3) as usize;
        hist[mean] += 1;
    }
    // Keep stock 5x stretch above 35 on standard dark DBD intros, while lifting the black floor
    // automatically on ReShade lifted-gamma presets whose lower-quartile background exceeds 40.
    let mut acc = 0usize;
    let p25_target = total / 4;
    let mut p25 = 35i32;
    for (v, &c) in hist.iter().enumerate() {
        acc += c as usize;
        if acc >= p25_target {
            p25 = v as i32;
            break;
        }
    }
    let black = if p25 > 44 { (p25 - 6).clamp(35, 95) } else { 35 };
    for pixel in pixels.chunks_exact_mut(4) {
        let mean = ((i32::from(pixel[0]) + i32::from(pixel[1]) + i32::from(pixel[2])) / 3) - black;
        let value = (mean * 5).clamp(0, 255) as u8;
        pixel.copy_from_slice(&[value, value, value, 255]);
    }
    Frame::from_bgra_at(frame.width, frame.height, pixels, frame.origin_x, frame.origin_y, frame.captured_at)
}

pub fn fold(s: &str) -> String {
    let mut out = String::new();
    let mut prev_space = true;
    for ch in s.to_lowercase().chars() {
        // Expand ligatures & sharp-s before single-char folding.
        match ch {
            'ß' => {
                out.push_str("ss");
                prev_space = false;
                continue;
            }
            'œ' => {
                out.push_str("oe");
                prev_space = false;
                continue;
            }
            'æ' => {
                out.push_str("ae");
                prev_space = false;
                continue;
            }
            _ => {}
        }
        let c = match ch {
            'ё' => 'е',
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ą' => 'a',
            'é' | 'è' | 'ê' | 'ë' | 'ę' => 'e',
            'í' | 'ì' | 'î' | 'ï' | 'ı' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ñ' | 'ń' => 'n',
            'ç' | 'ć' => 'c',
            'ł' => 'l',
            'ś' | 'ş' => 's',
            'ź' | 'ż' => 'z',
            'ğ' => 'g',
            'ї' => 'і',
            _ => ch,
        };
        if c.is_alphanumeric() {
            out.push(c);
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_string()
}

/// Checks bottom-right OCR lines for Dead by Daylight endgame/post-match screen buttons
/// ("ПРОДОЛЖИТЬ", "CONTINUE", "НАБЛЮДАТЬ", "SPECTATE", tally headers) as well as standalone
/// pre-match lobby buttons ("PLAY", "READY", "CANCEL", "ИГРАТЬ", "ГОТОВ", "ГОТОВО", "ОТМЕНА", "BLOODWEB").
pub fn is_endgame_ocr(lines: &[String]) -> bool {
    const ENDGAME_BUTTONS: &[&str] = &[
        // Primary bottom-right post-match button (RU / EN / DE / FR / ES / PL / IT / PT)
        "продолжить",
        "continue",
        "наблюдать",
        "spectate",
        "weiter",
        "continuer",
        "continuar",
        "kontynuuj",
        "continua",
    ];
    const ENDGAME_KEYWORDS: &[&str] = &[
        // Post-match tally / scoreboard headers and unmistakable lobby indicators
        "итоги матча",
        "scoreboard",
        "bloodpoints earned",
        "очки крови",
        "заработано очков крови",
        "таблица счета",
        "entity displeased",
        "сущность недовольна",
        "brutal killer",
        "ruthless killer",
        "merciless killer",
        "безжалостный убийца",
        "жестокий убийца",
        "беспощадный убийца",
        "кровавая паутина",
        "bloodweb",
        "найти матч",
        "find match",
        "searching for match",
        "looking for a match",
        "looking for match",
        "поиск матча",
        "своя игра",
        "custom game",
    ];
    const LOBBY_STANDALONE_BUTTONS: &[&str] = &[
        "play",
        "ready",
        "ready up",
        "cancel",
        "unready",
        "start",
        "start match",
        "find match",
        "loadout",
        "bloodweb",
        "играть",
        "готов",
        "готово",
        "отмена",
        "отменить",
        "не готов",
        "начать",
        "начать матч",
        "начать игру",
        "найти матч",
        "looking for match",
        "поиск матча",
        "снаряжение",
        "приготовиться",
        "покинуть лобби",
        "leave lobby",
        "главное меню",
    ];
    let matches_button = |text: &str, text_compact: &str, list: &[&str]| -> bool {
        list.iter().any(|&btn| {
            if text == btn {
                return true;
            }
            let btn_compact = btn.replace(' ', "");
            btn_compact.chars().count() >= 6 && levenshtein(text_compact, &btn_compact) <= 1
        })
    };
    for raw in lines {
        let f = fold(raw);
        let nchars = f.chars().count();
        if nchars < 4 {
            continue;
        }
        let compact = f.replace(' ', "");
        if matches_button(&f, &compact, LOBBY_STANDALONE_BUTTONS)
            || matches_button(&f, &compact, ENDGAME_BUTTONS)
        {
            return true;
        }
        // Handle multi-button bottom-right lines merged by WinRT OCR (e.g. "SPECTATE CONTINUE",
        // "НАБЛЮДАТЬ ПРОДОЛЖИТЬ") WITHOUT matching mid-match Tab/Esc pause buttons ("LEAVE MATCH" /
        // "ПОКИНУТЬ МАТЧ") or gameplay tips/sentences like "Continue repairing the generator"!
        let words: Vec<&str> = f.split_whitespace().collect();
        // Main Menu bottom-left button (`QUIT [ESC]` / `ВЫХОД [ESC]` — never appears in mid-match Esc menu,
        // where bottom-left says `BACK [ESC]` and bottom-right says bare `QUIT`).
        if words.len() == 2 {
            let w0 = words[0];
            let w1 = words[1];
            let is_esc_tag = w1 == "esc" || w1 == "escl" || w1 == "esci" || w1 == "esc1";
            let is_quit_word = matches!(
                w0,
                "quit" | "qult" | "выход" | "beenden" | "quitter" | "salir" | "esci" | "sair" | "wyjdz"
            );
            if is_quit_word && is_esc_tag {
                return true;
            }
        }
        if (2..=4).contains(&words.len()) {
            let is_key_hint = |w: &str| {
                w.chars().count() == 1
                    || w.chars().all(|c| c.is_ascii_digit())
                    || matches!(
                        w,
                        "esc"
                            | "tab"
                            | "space"
                            | "enter"
                            | "ctrl"
                            | "alt"
                            | "shift"
                            | "lb"
                            | "rb"
                            | "lt"
                            | "rt"
                            | "lmb"
                            | "rmb"
                            | "f1"
                            | "f2"
                            | "f3"
                            | "f4"
                            | "f5"
                            | "f6"
                            | "f7"
                            | "f8"
                            | "f9"
                            | "f10"
                            | "f11"
                            | "f12"
                    )
            };
            let meaningful: Vec<&str> = words.iter().copied().filter(|w| !is_key_hint(w)).collect();
            if !meaningful.is_empty() {
                let all_buttons = meaningful.iter().all(|&w| {
                    matches_button(w, w, ENDGAME_BUTTONS)
                        || matches_button(w, w, LOBBY_STANDALONE_BUTTONS)
                });
                let joined_meaningful = meaningful.join(" ");
                let joined_compact = meaningful.concat();
                let phrase_button = matches_button(&joined_meaningful, &joined_compact, ENDGAME_BUTTONS)
                    || matches_button(&joined_meaningful, &joined_compact, LOBBY_STANDALONE_BUTTONS);
                if all_buttons || phrase_button {
                    return true;
                }
            }
        }
        if nchars < 5 {
            continue;
        }
        // Handle cursor hovering over the first letter of CONTINUE / ПРОДОЛЖИТЬ (e.g. "VAONTINUE", "(RONTINUE")
        if compact.chars().count() <= 12
            && (compact.ends_with("ontinue")
                || compact.ends_with("ontlnue")
                || compact.ends_with("родолжить"))
        {
            return true;
        }
        for &kw in ENDGAME_KEYWORDS {
            if f.contains(kw) {
                return true;
            }
        }
    }
    false
}

pub(super) fn compact(s: &str) -> String {
    fold(s).replace(' ', "")
}

pub(super) fn strip_suffix(s: &str) -> &str {
    let mut t = s.trim();
    if let Some(idx) = t.find(" - ") {
        t = t[..idx].trim();
    }
    if let Some(idx) = t.find('(') {
        t = t[..idx].trim();
    }
    for suf in [" III", " II", " IV", " V", " I", " 1", " 2", " 3"] {
        if let Some(st) = t.strip_suffix(suf) {
            return st.trim();
        }
    }
    t
}

/// Quick strided contrast check ensuring a boosted map frame contains actual bright text ink
/// (neither solid black nor saturated solid white) before paying for an OCR inference pass.
pub fn boosted_frame_has_ink(frame: &Frame) -> bool {
    if !frame.is_valid() || frame.width < 16 || frame.height < 8 {
        return false;
    }
    let step_y = (frame.height / 48).max(1);
    let step_x = (frame.width / 120).max(1);
    let mut bright = 0u32;
    let mut total = 0u32;
    let mut y = 0u32;
    while y < frame.height {
        let row = frame.row_bytes(y);
        let mut x = 0u32;
        while x < frame.width {
            let v = row[(x as usize) * 4];
            if v >= 120 {
                bright += 1;
            }
            total += 1;
            x += step_x;
        }
        y += step_y;
    }
    total > 0 && bright >= 6 && bright * 100 <= total * 92
}

pub fn levenshtein_bounded(a: &str, b: &str, max_d: usize) -> usize {
    const STACK_CAP: usize = 96;
    let mut a_stack = ['\0'; STACK_CAP];
    let mut b_stack = ['\0'; STACK_CAP];
    let mut a_len = 0usize;
    for ch in a.chars() {
        if a_len < STACK_CAP {
            a_stack[a_len] = ch;
        }
        a_len += 1;
    }
    let mut b_len = 0usize;
    for ch in b.chars() {
        if b_len < STACK_CAP {
            b_stack[b_len] = ch;
        }
        b_len += 1;
    }
    if a_len.abs_diff(b_len) > max_d {
        return max_d + 1;
    }
    if a_len == 0 {
        return b_len;
    }
    if b_len == 0 {
        return a_len;
    }
    if a_len <= STACK_CAP && b_len <= STACK_CAP {
        let av = &a_stack[..a_len];
        let bv = &b_stack[..b_len];
        let mut prev = [0usize; STACK_CAP + 1];
        let mut cur = [0usize; STACK_CAP + 1];
        for (j, slot) in prev.iter_mut().enumerate().take(b_len + 1) {
            *slot = j;
        }
        for i in 1..=a_len {
            cur[0] = i;
            let mut row_min = i;
            let ac = av[i - 1];
            for j in 1..=b_len {
                let cost = usize::from(ac != bv[j - 1]);
                let v = (cur[j - 1] + 1).min(prev[j] + 1).min(prev[j - 1] + cost);
                cur[j] = v;
                if v < row_min {
                    row_min = v;
                }
            }
            if row_min > max_d {
                return max_d + 1;
            }
            prev[..=b_len].copy_from_slice(&cur[..=b_len]);
        }
        return prev[b_len];
    }
    let av: Vec<char> = a.chars().collect();
    let bv: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=bv.len()).collect();
    let mut cur = vec![0usize; bv.len() + 1];
    for i in 1..=av.len() {
        cur[0] = i;
        let mut row_min = i;
        for j in 1..=bv.len() {
            let cost = usize::from(av[i - 1] != bv[j - 1]);
            let v = (cur[j - 1] + 1).min(prev[j] + 1).min(prev[j - 1] + cost);
            cur[j] = v;
            if v < row_min {
                row_min = v;
            }
        }
        if row_min > max_d {
            return max_d + 1;
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[bv.len()]
}

pub fn levenshtein(a: &str, b: &str) -> usize {
    levenshtein_bounded(a, b, usize::MAX / 2)
}

