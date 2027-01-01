use std::time::{Duration, Instant};

use tiny_skia::Pixmap;

use crate::config::{HexFontStyle, UiLang, UiTheme};

use super::aliases::{
    canonical_hex_name, display_for_lang, find_next_adjacent_idx, is_cursed,
    join_same_row_variants, known_title, resolve_ocr_line_reveal,
};
#[cfg(test)]
use super::aliases::parse_reveal;
use super::render::render_hex_overlay;

/// A negative icon match counts only when the gameplay HUD is independently visible.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HexSignal {
    Present,
    AbsentWithHud,
    Unavailable,
}

#[derive(Default)]
pub struct HexTracker {
    pub(super) names: Vec<&'static str>,
    local_names: Vec<&'static str>,
    remote_hexes: Vec<(String, Vec<&'static str>, Instant)>,
    last_notice: Vec<&'static str>,
    active: bool,
    local_active: bool,
    local_activated_at: Option<Instant>,
    seen_icon: bool,
    present_streak: Option<(Instant, Instant, u8)>,
    missing: Option<(Instant, Instant, u8)>,
    last_sample: Option<Instant>,
}

impl HexTracker {
    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn is_locally_active(&self) -> bool {
        self.local_active
    }

    /// True during the brief 1-2 frame Cursed-icon confirmation window before `local_active` commits.
    pub fn has_pending_local_icon(&self) -> bool {
        !self.local_active && self.present_streak.is_some()
    }

    #[cfg(test)]
    pub fn needs_name(&self) -> bool {
        self.active && self.names.is_empty()
    }

    pub fn local_needs_name(&self) -> bool {
        self.local_active && self.local_names.is_empty()
    }

    #[cfg(test)]
    pub fn has_names(&self) -> bool {
        !self.names.is_empty()
    }

    pub fn has_local_names(&self) -> bool {
        !self.local_names.is_empty()
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn names_snapshot(&self) -> Vec<String> {
        self.names.iter().map(|&n| n.to_string()).collect()
    }

    #[allow(dead_code)]
    pub fn local_names_snapshot(&self) -> Vec<String> {
        if self.local_active {
            self.local_names.iter().map(|&n| n.to_string()).collect()
        } else {
            Vec::new()
        }
    }

    /// Allocation-free borrow of locally confirmed Hex names for O(1) 62.5 Hz SWF change checks.
    pub fn local_names_slice(&self) -> &[&'static str] {
        if self.local_active {
            &self.local_names
        } else {
            &[]
        }
    }

    fn recompute_active_and_names(&mut self) -> bool {
        let prev_active = self.active;
        let prev_names = self.names.clone();
        self.active = self.local_active || !self.remote_hexes.is_empty();
        let mut union: Vec<&'static str> = Vec::new();
        if self.local_active {
            for &n in &self.local_names {
                if union.len() < 8 && !union.contains(&n) {
                    union.push(n);
                }
            }
        }
        for (_, peer_names, _) in &self.remote_hexes {
            for &n in peer_names {
                if union.len() < 8 && !union.contains(&n) {
                    union.push(n);
                }
            }
        }
        // Preserve existing display order for still-active Hexes so overlay rows never jump
        // when ownership transitions between welcome snapshot (""), remote peers, and local HUD.
        self.names.retain(|n| union.contains(n));
        for n in union {
            if self.names.len() < 8 && !self.names.contains(&n) {
                self.names.push(n);
            }
        }
        self.active != prev_active || self.names != prev_names
    }

    /// Clears locally detected Hex state (e.g. when SWF Economy Mode hands scanning to a remote
    /// teammate) while keeping remote teammates' Hexes intact so local state never freezes forever.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn clear_local_hex(&mut self) -> bool {
        if !self.local_active && self.local_names.is_empty() && self.present_streak.is_none() {
            return false;
        }
        self.local_active = false;
        self.local_activated_at = None;
        self.local_names.clear();
        self.last_notice.clear();
        self.seen_icon = false;
        self.present_streak = None;
        self.missing = None;
        self.recompute_active_and_names()
    }

    /// Clears all remote teammate Hex entries (e.g. when leaving/switching SWF rooms) while
    /// keeping any locally detected Hex intact.
    pub fn clear_remote_hexes(&mut self) -> bool {
        if self.remote_hexes.is_empty() {
            return false;
        }
        self.remote_hexes.clear();
        let changed = self.recompute_active_and_names();
        if !self.active {
            self.last_notice.clear();
            self.missing = None;
        }
        changed
    }

    /// Removes a specific departed teammate's remote Hex entry without touching other teammates,
    /// the welcome snapshot bucket, or locally detected Hexes.
    pub fn remove_remote_peer(&mut self, peer_id: &str) -> bool {
        if peer_id.is_empty() {
            return false;
        }
        let before = self.remote_hexes.len();
        self.remote_hexes.retain(|(id, _, _)| id != peer_id);
        if self.remote_hexes.len() == before {
            return false;
        }
        let changed = self.recompute_active_and_names();
        if !self.active {
            self.last_notice.clear();
            self.missing = None;
        }
        changed
    }

    /// Prunes every tracked remote Hex owner not present in `keep_peers` (including the anonymous
    /// `""` welcome-snapshot bucket) without touching locally detected Hexes. Used for authoritative
    /// DirectHost recovery snapshots so stale owners clear even if absent from a lagging roster.
    pub fn retain_remote_peers(&mut self, keep_peers: &[String]) -> bool {
        let before = self.remote_hexes.len();
        self.remote_hexes
            .retain(|(id, _, _)| !id.is_empty() && keep_peers.iter().any(|k| k == id));
        if self.remote_hexes.len() == before {
            return false;
        }
        let changed = self.recompute_active_and_names();
        if !self.active {
            self.last_notice.clear();
            self.missing = None;
        }
        changed
    }

    /// Applies a teammate's SWF Hex update scoped by `peer_id`. Tracks local vs per-peer remote
    /// Hex activation independently so neither one peer's cleanse wipes another peer's active Hex
    /// (e.g. Bob cleansing Ruin while Carol still has Plaything) NOR local `AbsentWithHud` wipes
    /// a remote teammate's personal Hex!
    pub fn apply_remote_hex_state_from(
        &mut self,
        peer_id: &str,
        active: bool,
        names: &[String],
    ) -> bool {
        if active {
            let now = Instant::now();
            let mut canon_names = Vec::new();
            for raw in names {
                if let Some(canon) = canonical_hex_name(raw) {
                    if canon_names.len() < 8 && !canon_names.contains(&canon) {
                        canon_names.push(canon);
                    }
                }
            }
            if !peer_id.is_empty() {
                // Any names now explicitly owned by a live peer supersede the anonymous welcome
                // snapshot bucket (`""`), preventing an orphaned `""` entry from staying stuck
                // when that peer later cleanses!
                let mut drop_anon = false;
                if let Some((_, anon, _)) = self.remote_hexes.iter_mut().find(|(id, _, _)| id.is_empty()) {
                    anon.retain(|n| !canon_names.contains(n));
                    if anon.is_empty() {
                        drop_anon = true;
                    }
                }
                if drop_anon {
                    self.remote_hexes.retain(|(id, _, _)| !id.is_empty());
                }
            }
            if let Some((_, existing, updated_at)) =
                self.remote_hexes.iter_mut().find(|(id, _, _)| id == peer_id)
            {
                *updated_at = now;
                if peer_id.is_empty() {
                    for c in canon_names {
                        if existing.len() < 8 && !existing.contains(&c) {
                            existing.push(c);
                        }
                    }
                } else {
                    *existing = canon_names;
                }
            } else if self.remote_hexes.len() < 8 {
                self.remote_hexes.push((peer_id.to_string(), canon_names, now));
            }
            self.recompute_active_and_names()
        } else {
            let before = self.remote_hexes.len();
            self.remote_hexes.retain(|(id, _, _)| id != peer_id);
            if self.remote_hexes.len() == before && !peer_id.is_empty() {
                self.remote_hexes.retain(|(id, _, _)| !id.is_empty());
            }
            let changed = self.recompute_active_and_names();
            if !self.active {
                self.last_notice.clear();
                self.missing = None;
            }
            changed
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn apply_remote_hex_state(&mut self, active: bool, names: &[String]) -> bool {
        self.apply_remote_hex_state_from("", active, names)
    }

    pub fn clear(&mut self) -> bool {
        let changed = self.active;
        *self = Self::default();
        changed
    }

    /// Clears stale Match A Hexes on a missed-endgame Match B intro while preserving any local
    /// or remote Hexes already observed at or after `floor` (pre-map Hex before Map Intro OCR!).
    pub fn clear_for_new_match_intro(&mut self, floor: Instant) -> bool {
        let keep_local = self.local_active && self.local_activated_at.is_some_and(|at| at >= floor);
        if !keep_local {
            self.local_active = false;
            self.local_activated_at = None;
            self.local_names.clear();
            self.last_notice.clear();
            self.seen_icon = false;
            self.present_streak = None;
        }
        self.remote_hexes.retain(|(_, _, updated_at)| *updated_at >= floor);
        self.missing = None;
        if !keep_local {
            self.last_sample = None;
        }
        self.recompute_active_and_names()
    }

    pub fn interrupt_observation(&mut self) {
        self.missing = None;
    }

    pub fn render_signature(&self) -> u64 {
        let mut h = 0xcbf29ce484222325u64 ^ u64::from(self.active);
        for name in &self.names {
            h ^= name.len() as u64;
            h = h.wrapping_mul(0x100000001b3);
            for &b in name.as_bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x100000001b3);
            }
        }
        h
    }

    fn extract_positioned_page(
        signal: HexSignal,
        page: &[crate::vision::OcrLine],
        result: &mut Vec<&'static str>,
    ) {
        for (i, line) in page.iter().enumerate() {
            if let Some(name) = resolve_ocr_line_reveal(page, i) {
                if !result.contains(&name) {
                    result.push(name);
                }
            } else if is_cursed(&line.text) && signal == HexSignal::Present {
                if !result.contains(&"") {
                    result.push("");
                }
            } else if signal == HexSignal::Present {
                // Only match unprefixed catalog Hex names when the Cursed status icon is
                // actually present (non-Hex EXPOSED/OBLIVIOUS/BLINDNESS headers are handled
                // strictly on the immediately adjacent line via `resolve_ocr_line_reveal` above!).
                if let Some(name) = known_title(&line.text) {
                    if !result.contains(&name) {
                        result.push(name);
                    }
                } else if let Some(ni) = find_next_adjacent_idx(page, i) {
                    let row = join_same_row_variants(page, ni, i);
                    let mut found = known_title(&format!("{} {}", line.text.trim(), row.joined.trim()));
                    if found.is_none() && !row.has_bp_plus {
                        found = row
                            .filtered
                            .as_deref()
                            .and_then(|c| known_title(&format!("{} {}", line.text.trim(), c)));
                        if found.is_none() {
                            for &box_txt in &row.boxes {
                                if box_txt != row.joined && row.filtered.as_deref() != Some(box_txt) {
                                    if let Some(hit) =
                                        known_title(&format!("{} {}", line.text.trim(), box_txt))
                                    {
                                        found = Some(hit);
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    if let Some(name) = found {
                        if !result.contains(&name) {
                            result.push(name);
                        }
                    }
                }
            }
        }
    }

    fn extract_positioned_notices(
        signal: HexSignal,
        pages: &[Vec<crate::vision::OcrLine>],
    ) -> Vec<&'static str> {
        let mut result = Vec::new();
        for page in pages {
            Self::extract_positioned_page(signal, page, &mut result);
        }
        result
    }

    /// Stateless early-exit predicate for `WinOcr::recognize_positioned_until`: returns `true`
    /// as soon as a single OCR language page resolves at least one concrete Hex perk name!
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn page_resolves_hex_name(signal: HexSignal, page: &[crate::vision::OcrLine]) -> bool {
        Self::page_resolves_new_hex_name(signal, page, &[])
    }

    /// Early-exit predicate that stops once a page resolves a concrete Hex name not already in
    /// `known` (so a 2nd stacked Hex toast below an already-known Hex is not aborted on Pass 1).
    pub fn page_resolves_new_hex_name(
        signal: HexSignal,
        page: &[crate::vision::OcrLine],
        known: &[&'static str],
    ) -> bool {
        let mut names = Vec::new();
        Self::extract_positioned_page(signal, page, &mut names);
        names.iter().any(|name| !name.is_empty() && !known.contains(name))
    }

    #[cfg(test)]
    pub fn observe_positioned(
        &mut self,
        now: Instant,
        signal: HexSignal,
        pages: Option<&[Vec<crate::vision::OcrLine>]>,
    ) -> bool {
        self.observe_positioned_with_gap(now, signal, pages, Duration::from_millis(1500))
    }

    pub fn observe_positioned_with_gap(
        &mut self,
        now: Instant,
        signal: HexSignal,
        pages: Option<&[Vec<crate::vision::OcrLine>]>,
        streak_gap: Duration,
    ) -> bool {
        let notice = pages.map(|p| Self::extract_positioned_notices(signal, p));
        self.observe_notice(now, signal, notice, streak_gap)
    }

    #[cfg(test)]
    pub(super) fn observe(&mut self, now: Instant, signal: HexSignal, lines: Option<&[String]>) -> bool {
        let notice = lines.map(|lines| {
            lines
                .iter()
                .enumerate()
                .filter_map(|(i, line)| {
                    parse_reveal(line, lines.get(i + 1).map(String::as_str))
                        .or_else(|| is_cursed(line).then_some(""))
                })
                .collect()
        });
        self.observe_notice(now, signal, notice, Duration::from_millis(1500))
    }

    fn observe_notice(
        &mut self,
        now: Instant,
        signal: HexSignal,
        notice: Option<Vec<&'static str>>,
        streak_gap: Duration,
    ) -> bool {
        if self.last_sample.is_some_and(|at| now <= at) {
            return false;
        }
        self.last_sample = Some(now);

        let mut fresh_named_notice = false;
        if let Some(notice) = notice {
            for &name in &notice {
                let fresh = !self.last_notice.contains(&name);
                if !name.is_empty() {
                    fresh_named_notice |= fresh;
                }
                if !name.is_empty()
                    && (fresh || signal == HexSignal::Present || self.local_active)
                    && self.local_names.len() < 8
                    && !self.local_names.contains(&name)
                {
                    self.local_names.push(name);
                }
            }
            self.last_notice = notice;
        }

        // Track consecutive icon-only confirmation (>= 3 frames spanning >= 500ms) so a 1-frame
        // red world/UI flicker NEVER pops up a false Hex overlay, while `eff_gap` bridges blocking
        // EcoQoS Built-in OCR calls so slow OCR never deadlocks `present_streak` at count=1!
        let eff_gap = streak_gap.max(Duration::from_millis(1500));
        let confirmed_icon = if signal == HexSignal::Present {
            let (start, count) = self
                .present_streak
                .filter(|&(_, last, _)| now.saturating_duration_since(last) <= eff_gap)
                .map_or((now, 1), |(start, _, count)| (start, count.saturating_add(1)));
            self.present_streak = Some((start, now, count));
            self.local_active || (count >= 3 && now.saturating_duration_since(start) >= Duration::from_millis(500))
        } else {
            if signal == HexSignal::AbsentWithHud {
                self.present_streak = None;
            }
            false
        };

        if fresh_named_notice || confirmed_icon {
            let was_local = self.local_active;
            self.local_active = true;
            if !was_local || fresh_named_notice {
                self.local_activated_at = Some(now);
            }
            self.missing = None;
            self.seen_icon |= signal == HexSignal::Present;
        } else if signal == HexSignal::AbsentWithHud
            && self.local_active
            && (self.seen_icon || self.last_notice.is_empty())
        {
            // Confirm the loss of the local Cursed status with consecutive fresh HUD frames.
            // Only expire `local_active` here — if remote teammates still hold active Hexes
            // (e.g. Plaything on a teammate), keep those remote Hexes active until they cleanse!
            let (start, count) = self
                .missing
                .filter(|&(_, last, _)| now.saturating_duration_since(last) <= eff_gap)
                .map_or((now, 1), |(start, _, count)| (start, count.saturating_add(1)));
            self.missing = Some((start, now, count));
            let (min_frames, min_dur) = if self.seen_icon {
                (8u8, Duration::from_secs(3))
            } else {
                (24u8, Duration::from_secs(8))
            };
            if count >= min_frames && now.saturating_duration_since(start) >= min_dur {
                self.local_active = false;
                self.local_activated_at = None;
                self.local_names.clear();
                self.last_notice.clear();
                self.seen_icon = false;
                self.missing = None;
            }
        } else if signal != HexSignal::Unavailable {
            self.interrupt_observation();
        }
        self.recompute_active_and_names()
    }

    /// Applies delayed multi-language OCR notice lines for an already-observed frame WITHOUT
    /// re-incrementing `present_streak` or `missing` counters, so slow WinRT OCR on `rising_edge`
    /// never stalls icon presence past the 850ms streak gap!
    pub fn apply_ocr_lines(
        &mut self,
        signal: HexSignal,
        pages: &[Vec<crate::vision::OcrLine>],
    ) -> bool {
        let notice = Self::extract_positioned_notices(signal, pages);
        let mut fresh_named_notice = false;
        for &name in &notice {
            let fresh = !self.last_notice.contains(&name);
            if !name.is_empty() {
                fresh_named_notice |= fresh;
            }
            if !name.is_empty()
                && (fresh || signal == HexSignal::Present || self.local_active)
                && self.local_names.len() < 8
                && !self.local_names.contains(&name)
            {
                self.local_names.push(name);
            }
        }
        self.last_notice = notice;
        if fresh_named_notice {
            self.local_active = true;
            self.local_activated_at = Some(self.last_sample.unwrap_or_else(Instant::now));
            self.missing = None;
            self.seen_icon |= signal == HexSignal::Present;
        }
        self.recompute_active_and_names()
    }

    /// Merges Stage 2 sub-crop OCR results without clobbering `last_notice` when a targeted crop
    /// returns empty or only sees a subset of active toasts.
    pub fn merge_fallback_ocr_lines(
        &mut self,
        signal: HexSignal,
        pages: &[Vec<crate::vision::OcrLine>],
    ) -> bool {
        let notice = Self::extract_positioned_notices(signal, pages);
        let mut fresh_named_notice = false;
        for &name in &notice {
            if name.is_empty() {
                continue;
            }
            let fresh = !self.last_notice.contains(&name);
            fresh_named_notice |= fresh;
            if (fresh || signal == HexSignal::Present || self.local_active)
                && self.local_names.len() < 8
                && !self.local_names.contains(&name)
            {
                self.local_names.push(name);
            }
            if fresh {
                self.last_notice.push(name);
            }
        }
        if fresh_named_notice {
            self.local_active = true;
            self.local_activated_at = Some(self.last_sample.unwrap_or_else(Instant::now));
            self.missing = None;
            self.seen_icon |= signal == HexSignal::Present;
        }
        self.recompute_active_and_names()
    }

    #[cfg(test)]
    pub fn render(&self, theme: UiTheme) -> Option<Pixmap> {
        self.render_in(theme, 304, 232)
    }

    #[allow(dead_code)]
    pub fn render_in(&self, theme: UiTheme, max_width: u32, max_height: u32) -> Option<Pixmap> {
        self.render_in_lang(theme, UiLang::Ru, max_width, max_height)
    }

    #[allow(dead_code)]
    pub fn render_in_lang(
        &self,
        theme: UiTheme,
        lang: UiLang,
        max_width: u32,
        max_height: u32,
    ) -> Option<Pixmap> {
        self.render_in_lang_styled(theme, lang, HexFontStyle::default(), max_width, max_height)
    }

    pub fn render_in_lang_styled(
        &self,
        theme: UiTheme,
        lang: UiLang,
        font_style: HexFontStyle,
        max_width: u32,
        max_height: u32,
    ) -> Option<Pixmap> {
        if !self.active || max_width < 48 || max_height < 64 {
            return None;
        }
        let max_rows = if theme.is_quiet() {
            (max_height.saturating_sub(12) / 30) as usize
        } else {
            (max_height.saturating_sub(42) / 26) as usize
        };
        let unrecognized = self.names.is_empty();
        let rows: Vec<String> = if unrecognized {
            vec![lang.t("Название не распознано", "Name not recognized").to_string()]
        } else {
            self.names
                .iter()
                .take(max_rows)
                .map(|n| display_for_lang(n, lang))
                .collect()
        };
        let refs: Vec<&str> = rows.iter().map(String::as_str).collect();
        let width_cap = if theme.is_quiet() { 368 } else { 328 };
        render_hex_overlay(&refs, !unrecognized, theme, lang, font_style, max_width.min(width_cap))
    }

    /// Renders either the active hex list or a realistic sample preview for Edit / Free Layout mode.
    #[allow(dead_code)]
    pub fn render_preview_in(
        &self,
        theme: UiTheme,
        max_width: u32,
        max_height: u32,
    ) -> Option<Pixmap> {
        self.render_preview_in_lang_styled(theme, UiLang::Ru, HexFontStyle::default(), max_width, max_height)
    }

    #[allow(dead_code)]
    pub fn render_preview_in_lang(
        &self,
        theme: UiTheme,
        lang: UiLang,
        max_width: u32,
        max_height: u32,
    ) -> Option<Pixmap> {
        self.render_preview_in_lang_styled(theme, lang, HexFontStyle::default(), max_width, max_height)
    }

    pub fn render_preview_in_lang_styled(
        &self,
        theme: UiTheme,
        lang: UiLang,
        font_style: HexFontStyle,
        max_width: u32,
        max_height: u32,
    ) -> Option<Pixmap> {
        if self.active {
            return self.render_in_lang_styled(theme, lang, font_style, max_width, max_height);
        }
        if max_width < 48 || max_height < 64 {
            return None;
        }
        let sample = if lang.is_en() {
            ["Hex: Ruin", "Hex: Undying", "Hex: Blood Favour"]
        } else {
            ["Погибель (Ruin)", "Не-смерть (Undying)", "Благоволение крови"]
        };
        let width_cap = if theme.is_quiet() { 368 } else { 328 };
        render_hex_overlay(&sample, true, theme, lang, font_style, max_width.min(width_cap))
    }
}

