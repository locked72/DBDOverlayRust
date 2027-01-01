use std::sync::Arc;

use crate::capture::Frame;
use windows::core::HSTRING;
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;

use super::builtin_ocr::{self, BuiltinOcrEngine};
use super::resize_bgra;

/// Native WinRT Windows.Media.Ocr
/// - Loads ALL installed Windows OCR language packs via `OcrEngine::AvailableRecognizerLanguages()`
///   (supports English, Russian, German, French, Spanish, Polish, etc. seamlessly!)
/// - Forces opaque alpha = 255 on BGRA buffers (fixes blank transparent frames from GDI GetDIBits!)
/// - Runs dual-pass OCR on DBD map title ROIs: high-contrast white-text mask (for noisy 3D backgrounds) + raw BGRA!
#[derive(Debug, Clone)]
pub struct OcrLine {
    pub text: String,
    pub bounds: (f32, f32, f32, f32), // left, top, right, bottom in frame pixels
}

pub struct WinOcr {
    engines: Vec<(String, OcrEngine)>,
    builtin: Option<Arc<BuiltinOcrEngine>>,
    max_dim: u32,
    // COM init/uninit must be paired on the same thread.
    apartment: Option<std::marker::PhantomData<std::rc::Rc<()>>>,
}

impl Drop for WinOcr {
    fn drop(&mut self) {
        self.engines.clear();
        if self.apartment.is_some() {
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

/// Keeps the Windows process-wide Multi-Threaded Apartment (MTA) pinned alive for the lifetime of
/// the process via `CoIncrementMTAUsage()`.
///
/// `windows-rs` caches WinRT activation factories (`IOcrEngineStatics`, `ILanguageFactory`,
/// `IGraphicsCaptureItemInterop`, etc.) in process-wide static `FactoryCache` slots. Without this
/// pin, dropping the last worker thread's `CoInitializeEx(COINIT_MULTITHREADED)` / `RoInitialize`
/// drops the process MTA refcount to 0, unloading `Windows.Media.Ocr.dll` and leaving dangling
/// vtable pointers that crash the next WinRT call with `0xc0000005` (`STATUS_ACCESS_VIOLATION`).
pub(crate) fn ensure_process_mta() {
    static PIN: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    PIN.get_or_init(|| {
        let _ = unsafe { windows::Win32::System::Com::CoIncrementMTAUsage() };
    });
}

impl WinOcr {
    pub fn new() -> Self {
        ensure_process_mta();
        // Ensure COM/WinRT MTA is explicitly initialized on whichever thread constructs WinOcr
        let apartment = unsafe {
            windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_MULTITHREADED,
            ).is_ok().then_some(std::marker::PhantomData)
        };
        let max_dim = OcrEngine::MaxImageDimension().unwrap_or(2400).clamp(512, 2400);
        let mut engines: Vec<(String, OcrEngine)> = Vec::new();
        let mut seen = std::collections::HashSet::new();

        // 1. Dynamically enumerate ALL installed Windows OCR language packs (RU & EN prioritized first).
        if let Ok(avail) = OcrEngine::AvailableRecognizerLanguages() {
            let mut langs: Vec<(u8, String, Language)> = Vec::new();
            for lang in avail {
                let tag = lang.LanguageTag().map(|s| s.to_string()).unwrap_or_default();
                let low = tag.to_ascii_lowercase();
                let prio = if low.starts_with("ru") {
                    0
                } else if low.starts_with("en") {
                    1
                } else {
                    2
                };
                langs.push((prio, tag, lang));
            }
            langs.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            for (_, tag, lang) in langs {
                if let Ok(eng) = OcrEngine::TryCreateFromLanguage(&lang) {
                    let actual_tag = eng
                        .RecognizerLanguage()
                        .and_then(|l| l.LanguageTag())
                        .map(|s| s.to_string())
                        .unwrap_or(tag);
                    if seen.insert(actual_tag.to_ascii_lowercase()) {
                        engines.push((actual_tag, eng));
                    }
                }
            }
        }

        // 2. Curated fallback probe list if AvailableRecognizerLanguages returned empty/partial results.
        if engines.is_empty() {
            let all_tags = [
                "ru", "ru-RU", "en-US", "en-GB", "de-DE", "fr-FR", "es-ES", "es-MX",
                "it-IT", "pl-PL", "pt-BR", "tr-TR", "uk-UA", "th-TH", "ja", "ko", "zh-Hans-CN", "zh-Hant-TW",
            ];
            for tag in all_tags {
                if let Ok(lang) = Language::CreateLanguage(&HSTRING::from(tag)) {
                    if OcrEngine::IsLanguageSupported(&lang).unwrap_or(false) {
                        if let Ok(eng) = OcrEngine::TryCreateFromLanguage(&lang) {
                            let actual_tag = eng
                                .RecognizerLanguage()
                                .and_then(|l| l.LanguageTag())
                                .map(|s| s.to_string())
                                .unwrap_or_else(|_| tag.to_string());
                            if seen.insert(actual_tag.to_ascii_lowercase()) {
                                engines.push((actual_tag, eng));
                            }
                        }
                    }
                }
            }
        }
        if let Ok(eng) = OcrEngine::TryCreateFromUserProfileLanguages() {
            let actual_tag = eng
                .RecognizerLanguage()
                .and_then(|l| l.LanguageTag())
                .map(|s| s.to_string())
                .unwrap_or_else(|_| "user-profile".to_string());
            if seen.insert(actual_tag.to_ascii_lowercase()) {
                engines.push((actual_tag, eng));
            }
        }

        // Hybrid fallback: when native Windows OCR has zero language packs (e.g. stripped/LTSC/AtlasOS/ReviOS
        // Windows or fresh Windows 11 without Language.OCR) — OR if the user previously downloaded the built-in
        // offline RU+EN models — attach the process-wide shared Pure-Rust RTen PaddleOCR engine (~15 ms load).
        let builtin = if engines.is_empty() {
            builtin_ocr::get_or_load_cached()
        } else {
            builtin_ocr::try_get_ready().or_else(builtin_ocr::get_or_load_cached)
        };

        Self { engines, builtin, max_dim, apartment }
    }

    pub fn is_using_builtin(&self) -> bool {
        self.engines.is_empty() && self.active_builtin().is_some()
    }

    pub fn needs_builtin_download(&self) -> bool {
        self.engines.is_empty() && self.active_builtin().is_none()
    }

    pub(super) fn wants_builtin_supplement_for(has_ru: bool, has_en: bool, has_builtin: bool) -> bool {
        !has_builtin && (!has_ru || !has_en)
    }

    /// True when Built-in offline RU+EN OCR is not yet cached and native WinRT OCR is either
    /// absent or missing English/Russian (e.g. Russian-only Windows playing DBD in English).
    pub fn wants_builtin_supplement(&self) -> bool {
        Self::wants_builtin_supplement_for(
            self.native_has_prefix("ru"),
            self.native_has_prefix("en"),
            self.active_builtin().is_some(),
        )
    }

    fn active_builtin(&self) -> Option<Arc<BuiltinOcrEngine>> {
        self.builtin.clone().or_else(builtin_ocr::try_get_ready)
    }

    fn native_has_prefix(&self, prefix: &str) -> bool {
        self.engines
            .iter()
            .any(|(tag, _)| tag.to_ascii_lowercase().starts_with(prefix))
    }

    fn native_missing_ru_or_en(&self, lang_mode: i32) -> bool {
        match lang_mode {
            2 => !self.native_has_prefix("en"),
            3 => !self.native_has_prefix("ru"),
            _ => !self.native_has_prefix("en") || !self.native_has_prefix("ru"),
        }
    }

    pub fn installed_languages(&self) -> Vec<String> {
        let mut langs: Vec<String> = self.engines.iter().map(|(t, _)| t.clone()).collect();
        if self.active_builtin().is_some() {
            for tag in ["ru-RU", "en-US"] {
                let prefix = &tag[..2];
                if !langs.iter().any(|t| t.to_ascii_lowercase().starts_with(prefix)) {
                    langs.push(tag.to_string());
                }
            }
        }
        langs
    }

    /// Returns only the native Windows WinRT OCR language packs (without Built-in RU+EN).
    pub fn native_languages(&self) -> Vec<String> {
        self.engines.iter().map(|(t, _)| t.clone()).collect()
    }

    /// True when native Windows WinRT OCR is active, missing RU or EN, and Built-in RU+EN OCR is
    /// attached as a hybrid supplement.
    pub fn uses_builtin_supplement(&self) -> bool {
        !self.engines.is_empty() && self.native_missing_ru_or_en(0) && self.active_builtin().is_some()
    }

    #[cfg(test)]
    pub(super) fn retain_native_prefix(&mut self, prefix: &str) {
        self.engines
            .retain(|(tag, _)| tag.to_ascii_lowercase().starts_with(prefix));
    }

    /// True when native Pass 1 already proves the frame is solely Bloodpoint score event(s):
    /// every non-score line is spatially paired with an adjacent `+NNN` score (or ends with
    /// `+NNN`) and zero Hex status headers exist on the page.
    pub(super) fn is_pure_bloodpoint_pages(pages: &[Vec<OcrLine>]) -> bool {
        let is_bp_score = |text: &str| {
            let t = text.trim();
            t.starts_with('+')
                && t[1..].trim().chars().filter(|c| c.is_ascii_digit()).count() >= 2
                && t[1..].trim().chars().all(|c| c.is_ascii_digit() || c == ',' || c == '.')
        };
        let mut saw_any = false;
        for page in pages {
            if page.is_empty() {
                continue;
            }
            saw_any = true;
            let score_bounds: Vec<(f32, f32, f32, f32)> = page
                .iter()
                .filter(|l| is_bp_score(&l.text))
                .map(|l| l.bounds)
                .collect();
            let mut has_any_score = !score_bounds.is_empty();
            let mut non_score_lines = 0usize;
            for line in page {
                let t = line.text.trim();
                if t.is_empty() || is_bp_score(t) {
                    continue;
                }
                if crate::hex_tracker::is_hex_status_header(t) {
                    return false;
                }
                if t.split_whitespace().last().is_some_and(is_bp_score) {
                    has_any_score = true;
                    continue;
                }
                non_score_lines += 1;
                let (lx1, ly1, lx2, ly2) = line.bounds;
                let lh = (ly2 - ly1).max(1.0);
                let paired = score_bounds.iter().any(|&(sx1, sy1, sx2, sy2)| {
                    let h = lh.max(sy2 - sy1);
                    let same_row = (ly2.min(sy2) - ly1.max(sy1)) >= h * 0.35;
                    let right_below = sy1 > ly1 && sy1 - ly2 <= h * 3.2;
                    let x_near = sx1 <= lx2 + h * 4.5 && lx1 <= sx2 + h * 4.5;
                    (same_row || right_below) && x_near
                });
                if !paired {
                    return false;
                }
            }
            if !has_any_score || non_score_lines > score_bounds.len() {
                return false;
            }
        }
        saw_any
    }

    /// Decides whether `mask_only` positioned OCR should run one bounded Built-in RU+EN supplement
    /// pass when native WinRT lacks RU or EN (e.g. white/gold `EXPOSED` on Russian-only Windows).
    pub(super) fn should_run_builtin_supplement_on_mask_only(
        native_missing_ru_or_en: bool,
        has_builtin: bool,
        pages: &[Vec<OcrLine>],
    ) -> bool {
        native_missing_ru_or_en && has_builtin && !Self::is_pure_bloodpoint_pages(pages)
    }

    /// `lang_mode`: 0 = All installed (RU+EN+...), 1 = RU + EN only, 2 = EN only, 3 = RU only
    pub fn recognize_frame_with_mode(&self, frame: &Frame, lang_mode: i32) -> Vec<String> {
        if !frame.is_valid() {
            return Vec::new();
        }
        let selected: Vec<&OcrEngine> = self
            .engines
            .iter()
            .filter(|(tag, _)| {
                let l = tag.to_ascii_lowercase();
                match lang_mode {
                    1 => l.starts_with("ru") || l.starts_with("en"),
                    2 => l.starts_with("en"),
                    3 => l.starts_with("ru"),
                    _ => true,
                }
            })
            .map(|(_, e)| e)
            .collect();
        let builtin_only =
            self.engines.is_empty() || ((lang_mode == 2 || lang_mode == 3) && selected.is_empty());
        let run_builtin = |builtin: &BuiltinOcrEngine, out: &mut Vec<String>| {
            let mut b_lines = builtin.recognize_frame(frame);
            if b_lines.is_empty() {
                if let Some(mask_frame) = Self::build_white_text_mask(frame, self.max_dim) {
                    b_lines = builtin.recognize_frame(&mask_frame);
                }
            }
            for l in b_lines {
                if !out.contains(&l) {
                    out.push(l);
                }
            }
        };
        if builtin_only {
            if let Some(builtin) = self.active_builtin() {
                let mut lines = Vec::new();
                run_builtin(&builtin, &mut lines);
                return lines;
            }
            if self.engines.is_empty() {
                return Vec::new();
            }
        }
        let active: Vec<&OcrEngine> = if selected.is_empty() {
            self.engines.iter().map(|(_, e)| e).collect()
        } else {
            selected
        };

        let mut lines = Vec::new();
        // Pass 1: High-contrast white-text isolation mask (skips blank pure-white masks to save CPU).
        if let Some(mask_frame) = Self::build_white_text_mask(frame, self.max_dim) {
            if let Some(sb_mask) = Self::frame_to_software_bitmap(&mask_frame, true) {
                Self::run_engines(&active, &sb_mask, &mut lines);
            }
        }
        // Pass 2: Raw opaque BGRA (upscaled 1.5x when tiny <90px, downscaled if > max_dim)
        let desired_raw = if frame.height > 0 && frame.height < 90 { 1.5f32 } else { 1.0f32 };
        let (resized_raw, _) = Self::scale_frame_bounded(frame, desired_raw, self.max_dim);
        let raw_pass = resized_raw.as_ref().unwrap_or(frame);
        if let Some(sb_raw) = Self::frame_to_software_bitmap(raw_pass, false) {
            Self::run_engines(&active, &sb_raw, &mut lines);
        }
        // Hybrid supplement: when native Windows OCR has only EN or only RU and the user has
        // built-in RU+EN OCR cached, also merge its lines in modes 0 ("All") and 1 ("RU+EN").
        if self.native_missing_ru_or_en(lang_mode) {
            if let Some(builtin) = self.active_builtin() {
                run_builtin(&builtin, &mut lines);
            }
        }
        lines
    }

    pub fn recognize_frame(&self, frame: &Frame) -> Vec<String> {
        self.recognize_frame_with_mode(frame, 0)
    }

    /// Single-pass OCR on a pre-binarized high-contrast frame (black ink on white paper, opaque alpha=255).
    /// Skips redundant `build_white_text_mask` pass (2x faster for enhanced HUD/Tab nickname strips).
    pub fn recognize_prepared_with_mode(&self, frame: &Frame, lang_mode: i32) -> Vec<String> {
        if !frame.is_valid() {
            return Vec::new();
        }
        let selected: Vec<&OcrEngine> = self
            .engines
            .iter()
            .filter(|(tag, _)| {
                let l = tag.to_ascii_lowercase();
                match lang_mode {
                    1 => l.starts_with("ru") || l.starts_with("en"),
                    2 => l.starts_with("en"),
                    3 => l.starts_with("ru"),
                    _ => true,
                }
            })
            .map(|(_, e)| e)
            .collect();
        let builtin_only =
            self.engines.is_empty() || ((lang_mode == 2 || lang_mode == 3) && selected.is_empty());
        if builtin_only {
            if let Some(builtin) = self.active_builtin() {
                return builtin.recognize_prepared(frame);
            }
            if self.engines.is_empty() {
                return Vec::new();
            }
        }
        let active: Vec<&OcrEngine> = if selected.is_empty() {
            self.engines.iter().map(|(_, e)| e).collect()
        } else {
            selected
        };
        let mut lines = Vec::new();
        let (resized, _) = Self::scale_frame_bounded(frame, 1.0, self.max_dim);
        let src = resized.as_ref().unwrap_or(frame);
        if let Some(sb) = Self::frame_to_software_bitmap(src, true) {
            Self::run_engines(&active, &sb, &mut lines);
        }
        if self.native_missing_ru_or_en(lang_mode) {
            if let Some(builtin) = self.active_builtin() {
                for l in builtin.recognize_prepared(frame) {
                    if !lines.contains(&l) {
                        lines.push(l);
                    }
                }
            }
        }
        lines
    }

    /// Single-pass positioned OCR on a pre-binarized high-contrast black-on-white frame (e.g.
    /// `enhance_hex_toast_for_ocr`). Skips `build_text_mask_with_scale` (which would invert
    /// black-on-white text to white-on-black!) on BOTH WinRT and Built-in RTen engines.
    pub fn recognize_prepared_positioned_until<F>(
        &self,
        frame: &Frame,
        ru_en: bool,
        mut on_page: F,
    ) -> Vec<Vec<OcrLine>>
    where
        F: FnMut(&[OcrLine]) -> bool,
    {
        if !frame.is_valid() {
            return Vec::new();
        }
        let is_ru_en = |tag: &str| {
            let low = tag.to_ascii_lowercase();
            low.starts_with("ru") || low.starts_with("en")
        };
        let limited = ru_en && self.engines.iter().any(|(tag, _)| is_ru_en(tag));
        let active: Vec<&OcrEngine> = self
            .engines
            .iter()
            .filter(|(tag, _)| !limited || is_ru_en(tag))
            .map(|(_, e)| e)
            .collect();
        let mut pages = Vec::new();
        let mut matched = false;
        if !active.is_empty() {
            let (resized, scale) = Self::scale_frame_bounded(frame, 1.0, self.max_dim);
            let src = resized.as_ref().unwrap_or(frame);
            if let Some(sb) = Self::frame_to_software_bitmap(src, true) {
                matched = Self::run_positioned_engines(&active, &sb, 1.0 / scale, &mut pages, &mut on_page);
            }
        }
        if !matched && (active.is_empty() || self.native_missing_ru_or_en(0)) {
            if let Some(builtin) = self.active_builtin() {
                let page = builtin.recognize_positioned(frame);
                if !page.is_empty() {
                    let _ = on_page(&page);
                    pages.push(page);
                }
            }
        }
        pages
    }

    /// Keep each engine's lines separate so callers can match spatially related text.
    /// Runs both Pass 1 (upscaled high-contrast mask, resilient to ReShade/small HUD) and
    /// Pass 2 (raw opaque BGRA) so thin colored/white notifications always read reliably!
    pub fn recognize_positioned(&self, frame: &Frame, ru_en: bool) -> Vec<Vec<OcrLine>> {
        self.recognize_positioned_until(frame, ru_en, |_| false)
    }

    /// Runs positioned WinRT OCR engine-by-engine (RU & EN prioritized first, then all remaining
    /// installed language packs) across Pass 1 (high-contrast text mask) and Pass 2 (raw opaque BGRA),
    /// stopping IMMEDIATELY as soon as `on_page` returns `true` (~50-75% less OCR CPU on hits!).
    pub fn recognize_positioned_until<F>(
        &self,
        frame: &Frame,
        ru_en: bool,
        on_page: F,
    ) -> Vec<Vec<OcrLine>>
    where
        F: FnMut(&[OcrLine]) -> bool,
    {
        self.recognize_positioned_until_opt(frame, ru_en, false, false, on_page)
    }

    /// Extended variant of `recognize_positioned_until`:
    /// - `skip_raw_if_mask_empty`: when `true`, skips Pass 2 (raw BGRA) if Pass 1 produced zero
    ///   real alphabetic words (`>= 3` letters).
    /// - `mask_only`: when `true`, skips Pass 2 unconditionally (used for low-priority speculative
    ///   white-only score/Tome frames with no Cursed icon and no crimson status header/icon).
    pub fn recognize_positioned_until_opt<F>(
        &self,
        frame: &Frame,
        ru_en: bool,
        skip_raw_if_mask_empty: bool,
        mask_only: bool,
        mut on_page: F,
    ) -> Vec<Vec<OcrLine>>
    where
        F: FnMut(&[OcrLine]) -> bool,
    {
        if !frame.is_valid() {
            return Vec::new();
        }
        let is_ru_en = |tag: &str| {
            let low = tag.to_ascii_lowercase();
            low.starts_with("ru") || low.starts_with("en")
        };
        let limited = ru_en && self.engines.iter().any(|(tag, _)| is_ru_en(tag));
        let active: Vec<&OcrEngine> = self
            .engines
            .iter()
            .filter(|(tag, _)| !limited || is_ru_en(tag))
            .map(|(_, e)| e)
            .collect();
        if active.is_empty() {
            if let Some(builtin) = self.active_builtin() {
                let mut pages = Vec::new();
                // PaddleOCR DBNet+SVTR performs best directly on natural color BGRA frames.
                let raw_page = builtin.recognize_positioned(frame);
                if !raw_page.is_empty() {
                    let stop = on_page(&raw_page);
                    pages.push(raw_page);
                    if stop {
                        return pages;
                    }
                }
                if mask_only {
                    return pages;
                }
                if skip_raw_if_mask_empty {
                    let has_real_word = pages.iter().flatten().any(|line| {
                        line.text.chars().filter(|c| c.is_alphabetic()).count() >= 3
                    });
                    if !has_real_word {
                        return pages;
                    }
                }
                // Run the high-contrast text-mask fallback whenever Pass 1 did not satisfy `on_page`
                // (even if Pass 1 read unrelated BP text or header-only `"CURSED"` without the subtitle!).
                if let Some((mask_frame, mask_scale)) =
                    Self::build_text_mask_with_scale(frame, true, self.max_dim)
                {
                    let inv = 1.0 / mask_scale.max(0.01);
                    let mask_page: Vec<OcrLine> = builtin
                        .recognize_positioned(&mask_frame)
                        .into_iter()
                        .map(|mut l| {
                            l.bounds = (
                                l.bounds.0 * inv,
                                l.bounds.1 * inv,
                                l.bounds.2 * inv,
                                l.bounds.3 * inv,
                            );
                            l
                        })
                        .collect();
                    if !mask_page.is_empty() {
                        let _ = on_page(&mask_page);
                        pages.push(mask_page);
                    }
                }
                return pages;
            }
            return Vec::new();
        }

        let mut pages = Vec::new();
        // Pass 1: Crisp high-contrast bright/red text mask (skip when blank white to save CPU)
        if let Some((mask_frame, mask_scale)) =
            Self::build_text_mask_with_scale(frame, true, self.max_dim)
        {
            if let Some(sb_mask) = Self::frame_to_software_bitmap(&mask_frame, true) {
                if Self::run_positioned_engines(&active, &sb_mask, 1.0 / mask_scale, &mut pages, &mut on_page) {
                    return pages;
                }
            }
        }
        if mask_only {
            if Self::should_run_builtin_supplement_on_mask_only(
                self.native_missing_ru_or_en(0),
                self.active_builtin().is_some(),
                &pages,
            ) {
                if let Some(builtin) = self.active_builtin() {
                    let raw_page = builtin.recognize_positioned(frame);
                    if !raw_page.is_empty() {
                        let _ = on_page(&raw_page);
                        pages.push(raw_page);
                    }
                }
            }
            return pages;
        }
        if skip_raw_if_mask_empty {
            let has_real_word = pages.iter().flatten().any(|line| {
                line.text.chars().filter(|c| c.is_alphabetic()).count() >= 3
            });
            if !has_real_word {
                return pages;
            }
        }
        // Pass 2: Raw opaque BGRA (upscaled 2.0x on 720p / 1.5x on 1080p-1440p so 8-10px muted
        // silver-grey DBD Hex subtitles cross WinRT OCR's ~12px minimum cap height!).
        let desired_raw = if frame.height > 0 && frame.height < 380 {
            2.0f32
        } else if frame.height > 0 && frame.height < 720 {
            1.5f32
        } else {
            1.0f32
        };
        let (resized_raw, raw_scale) = Self::scale_frame_bounded(frame, desired_raw, self.max_dim);
        let raw_frame = resized_raw.as_ref().unwrap_or(frame);
        if let Some(sb_raw) = Self::frame_to_software_bitmap(raw_frame, false) {
            if Self::run_positioned_engines(&active, &sb_raw, 1.0 / raw_scale, &mut pages, &mut on_page) {
                return pages;
            }
        }
        // Hybrid supplement: if native WinRT lacks RU or EN and Built-in RU+EN OCR is cached,
        // fall through to Built-in OCR when native passes did not resolve the target text.
        if self.native_missing_ru_or_en(0) {
            if let Some(builtin) = self.active_builtin() {
                let raw_page = builtin.recognize_positioned(frame);
                if !raw_page.is_empty() {
                    let _ = on_page(&raw_page);
                    pages.push(raw_page);
                }
            }
        }
        pages
    }

    fn run_positioned_engines<F>(
        active: &[&OcrEngine],
        sb: &SoftwareBitmap,
        inv_scale: f32,
        out: &mut Vec<Vec<OcrLine>>,
        on_page: &mut F,
    ) -> bool
    where
        F: FnMut(&[OcrLine]) -> bool,
    {
        for engine in active {
            let Ok(op) = engine.RecognizeAsync(sb) else { continue };
            let Ok(res) = op.get() else { continue };
            let Ok(lines) = res.Lines() else { continue };
            let Ok(count) = lines.Size() else { continue };
            let mut page = Vec::new();
            for i in 0..count {
                let Ok(line) = lines.GetAt(i) else { continue };
                let (Ok(text), Ok(words)) = (line.Text(), line.Words()) else { continue };
                let mut bounds = (f32::INFINITY, f32::INFINITY, 0.0_f32, 0.0_f32);
                for j in 0..words.Size().unwrap_or(0) {
                    if let Ok(rect) = words.GetAt(j).and_then(|word| word.BoundingRect()) {
                        bounds.0 = bounds.0.min(rect.X * inv_scale);
                        bounds.1 = bounds.1.min(rect.Y * inv_scale);
                        bounds.2 = bounds.2.max((rect.X + rect.Width) * inv_scale);
                        bounds.3 = bounds.3.max((rect.Y + rect.Height) * inv_scale);
                    }
                }
                if bounds.0 < bounds.2 && bounds.1 < bounds.3 {
                    page.push(OcrLine { text: text.to_string(), bounds });
                }
            }
            if !page.is_empty() {
                let stop = on_page(&page);
                out.push(page);
                if stop {
                    return true;
                }
            }
        }
        false
    }

    fn run_engines(engines: &[&OcrEngine], sb: &SoftwareBitmap, out: &mut Vec<String>) {
        for eng in engines {
            if let Ok(op) = eng.RecognizeAsync(sb) {
                if let Ok(res) = op.get() {
                    let mut pushed_any = false;
                    // Iterate real WinRT OcrLine entries so 2-line DBD banners stay split per-line
                    // (critical for Levenshtein typo tolerance on map titles and endgame buttons!)
                    if let Ok(ocr_lines) = res.Lines() {
                        if let Ok(n) = ocr_lines.Size() {
                            for i in 0..n {
                                if let Ok(line) = ocr_lines.GetAt(i) {
                                    if let Ok(txt) = line.Text() {
                                        let p = txt.to_string().trim().to_string();
                                        if p.chars().count() >= 2 {
                                            pushed_any = true;
                                            if !out.contains(&p) {
                                                out.push(p);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if !pushed_any {
                        if let Ok(txt) = res.Text() {
                            let s = txt.to_string();
                            for part in s.lines() {
                                let p = part.trim().to_string();
                                if p.chars().count() >= 2 && !out.contains(&p) {
                                    out.push(p);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Computes a uniform scale clamped so neither output dimension exceeds `max_dim`
    /// (`OcrEngine::MaxImageDimension`, typically 2400px). Prevents silent WinRT OCR failures on 4K/32:9.
    pub(super) fn clamp_ocr_scale(w: u32, h: u32, desired_scale: f32, max_dim: u32) -> f32 {
        let max_s_w = max_dim as f32 / w.max(1) as f32;
        let max_s_h = max_dim as f32 / h.max(1) as f32;
        desired_scale.min(max_s_w).min(max_s_h).max(0.01)
    }

    fn scale_frame_bounded(frame: &Frame, desired_scale: f32, max_dim: u32) -> (Option<Frame>, f32) {
        let eff = Self::clamp_ocr_scale(frame.width, frame.height, desired_scale, max_dim);
        if (eff - 1.0).abs() <= 0.015 && frame.width <= max_dim && frame.height <= max_dim {
            return (None, 1.0);
        }
        let nw = ((frame.width as f32 * eff).round() as u32).clamp(1, max_dim);
        let nh = ((frame.height as f32 * eff).round() as u32).clamp(1, max_dim);
        let actual_scale = nw as f32 / frame.width.max(1) as f32;
        (Some(resize_bgra(frame, nw, nh)), actual_scale)
    }

    /// Isolates crisp white/light-gray (and optionally red status) DBD text glyphs as black ink on pure white.
    /// Returns `None` when the mask is effectively blank or solid black (skips wasted WinRT / DBNet passes!).
    fn build_white_text_mask(frame: &Frame, max_dim: u32) -> Option<Frame> {
        Self::build_text_mask_with_scale(frame, false, max_dim).map(|(f, _)| f)
    }

    pub(super) fn build_text_mask_with_scale(
        frame: &Frame,
        include_red_headers: bool,
        max_dim: u32,
    ) -> Option<(Frame, f32)> {
        let desired = if include_red_headers {
            if frame.height > 0 && frame.height < 380 {
                2.0f32
            } else if frame.height > 0 && frame.height < 720 {
                1.5f32
            } else {
                1.0f32
            }
        } else if frame.height > 0 && frame.height < 90 {
            1.5f32
        } else {
            1.0f32
        };
        let (resized, scale) = Self::scale_frame_bounded(frame, desired, max_dim);
        let src = resized.as_ref().unwrap_or(frame);
        let dw = src.width as usize;
        let dh = src.height as usize;
        let total_px = dw * dh;
        if total_px < 64 {
            return None;
        }
        let mut out = vec![255u8; total_px * 4];
        let mut ink_px = 0usize;
        // Vertical background probe offset (~12px@1080p = 2.5% of notice_roi height) clears
        // DBD's 9-11px muted silver-grey Hex subtitles (`min_c = 108..144`) while rejecting
        // flat grey walls and sky/ground horizons where `up` or `dn` matches the pixel luma.
        let dy = if include_red_headers {
            (dh * 25 / 1000).clamp(5, 28)
        } else {
            0
        };
        for y in 0..dh {
            let srow = src.row_bytes(y as u32);
            let check_silver = include_red_headers && dy > 0 && y >= dy && y + dy < dh;
            let row_up = if check_silver { Some(src.row_bytes((y - dy) as u32)) } else { None };
            let row_dn = if check_silver { Some(src.row_bytes((y + dy) as u32)) } else { None };
            let drow = y * dw;
            for x in 0..dw {
                let si = x * 4;
                let b = srow[si];
                let g = srow[si + 1];
                let r = srow[si + 2];
                let max_c = r.max(g).max(b);
                let min_c = r.min(g).min(b);
                // Widened chroma (<= 75) keeps white text crisp under warm/cool ReShade LUTs without pulling fog!
                let is_white_text = min_c >= 145 && (max_c - min_c) <= 75;
                let is_silver_subtitle = if !is_white_text
                    && min_c >= 108
                    && (max_c - min_c) <= 60
                {
                    if let (Some(up), Some(dn)) = (row_up, row_dn) {
                        let luma = ((u16::from(b) * 29 + u16::from(g) * 150 + u16::from(r) * 77) >> 8) as u8;
                        let lu = ((u16::from(up[si]) * 29 + u16::from(up[si + 1]) * 150 + u16::from(up[si + 2]) * 77) >> 8) as u8;
                        let ld = ((u16::from(dn[si]) * 29 + u16::from(dn[si + 1]) * 150 + u16::from(dn[si + 2]) * 77) >> 8) as u8;
                        luma >= lu.saturating_add(32) && luma >= ld.saturating_add(32)
                    } else {
                        false
                    }
                } else {
                    false
                };
                let is_red_header = include_red_headers
                    && r >= 135
                    && r.saturating_sub(g.max(b)) >= 45
                    && g <= 130
                    && b <= 130;
                if is_white_text || is_silver_subtitle || is_red_header {
                    ink_px += 1;
                    let di = (drow + x) * 4;
                    out[di] = 0;
                    out[di + 1] = 0;
                    out[di + 2] = 0;
                    out[di + 3] = 255;
                }
            }
        }
        if ink_px < 12 || ink_px * 100 > total_px * 92 {
            return None;
        }
        Some((
            Frame::from_bgra_at(
                dw as u32,
                dh as u32,
                out,
                frame.origin_x,
                frame.origin_y,
                frame.captured_at,
            ),
            scale,
        ))
    }

    fn frame_to_software_bitmap(frame: &Frame, already_opaque: bool) -> Option<SoftwareBitmap> {
        // CRITICAL:
        // 1. Force alpha = 255 on every pixel (GDI GetDIBits BI_RGB often leaves alpha = 0).
        // 2. Use standalone DataWriter::new() and call DetachBuffer() WITHOUT StoreAsync()
        //    (StoreAsync flushes/empties the DataWriter so DetachBuffer would return 0 bytes!).
        let writer = DataWriter::new().ok()?;
        if already_opaque {
            let contig = frame.contiguous_bgra();
            writer.WriteBytes(&contig).ok()?;
        } else {
            let row_bytes = (frame.width as usize) * 4;
            let mut opaque = vec![0u8; row_bytes * (frame.height as usize)];
            for (y, row) in frame.rows().enumerate() {
                let dst = &mut opaque[y * row_bytes..(y + 1) * row_bytes];
                dst.copy_from_slice(row);
                for px in dst.chunks_exact_mut(4) {
                    px[3] = 255;
                }
            }
            writer.WriteBytes(&opaque).ok()?;
        }
        let buf = writer.DetachBuffer().ok()?;
        SoftwareBitmap::CreateCopyFromBuffer(
            &buf,
            BitmapPixelFormat::Bgra8,
            frame.width as i32,
            frame.height as i32,
        )
        .ok()
    }
}

