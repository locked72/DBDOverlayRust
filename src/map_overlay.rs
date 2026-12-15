use image::{AnimationDecoder, ImageDecoder, ImageFormat, RgbaImage};
use serde::Deserialize;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tiny_skia::Pixmap;

use crate::capture::Frame;
use crate::config::Config;
use crate::overlay::{draw_text, fill_round_rect, fonts, stroke_round_rect, TextAlign};

pub const IMAGES_BASE: &str =
    "https://raw.githubusercontent.com/LucaFontanot/dbd-map-overlay/refs/heads/generated-pictures/";
pub const HENS_CALLOUTS_BASE: &str = "https://hens333.com";
pub const HENS_CALLOUTS_URL: &str = "https://hens333.com/callouts";

const EMBEDDED_MAP_NAMES: &str = include_str!("../assets/data/map_names.json");
const EMBEDDED_IMAGES_INDEX: &str = include_str!("../assets/data/images.json");
const EMBEDDED_HENS_CALLOUTS: &str = include_str!("../assets/data/hens_callouts.json");
const MAX_INDEX_BYTES: usize = 2 * 1024 * 1024;
const MAX_MAP_BYTES: usize = 24 * 1024 * 1024;

fn https_agent() -> Result<&'static ureq::Agent, String> {
    static AGENT: std::sync::OnceLock<Result<ureq::Agent, String>> = std::sync::OnceLock::new();
    let res = AGENT.get_or_init(|| {
        let tls = native_tls::TlsConnector::new().map_err(|e| format!("TLS init error: {e}"))?;
        Ok(ureq::AgentBuilder::new()
            .tls_connector(Arc::new(tls))
            .timeout_connect(std::time::Duration::from_secs(10))
            .timeout(std::time::Duration::from_secs(15))
            .build())
    });
    res.as_ref().map_err(Clone::clone)
}

pub fn url_encode_path(rel_path: &str) -> String {
    let mut out = String::with_capacity(rel_path.len() + 24);
    for b in rel_path.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'/' => {
                out.push(b as char);
            }
            _ => {
                out.push_str(&format!("%{:02X}", b));
            }
        }
    }
    out
}

fn read_limited(reader: impl Read, limit: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    reader.take(limit as u64 + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() > limit {
        return Err("Превышен допустимый размер загрузки".into());
    }
    if bytes.is_empty() {
        return Err("Получен пустой файл".into());
    }
    Ok(bytes)
}

fn http_get_bytes(url: &str, limit: usize) -> Result<Vec<u8>, String> {
    let ureq_err = match https_agent()
        .and_then(|agent| agent.get(url).call().map_err(|err| err.to_string()))
        .and_then(|response| read_limited(response.into_reader(), limit))
    {
        Ok(bytes) => return Ok(bytes),
        Err(err) => err,
    };

    // Fallback to Windows built-in curl.exe (uses system WinSSL/proxy, hidden console window)
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let curl = PathBuf::from(std::env::var_os("SystemRoot").ok_or("Не найдена папка Windows.")?)
        .join("System32/curl.exe");
    let mut child = std::process::Command::new(curl)
        .args(["-fsSL", "--max-time", "15", "--max-filesize", &limit.to_string(), url])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("HTTP ({ureq_err}) / curl ({e})"))?;
    let response = child.stdout.take().ok_or_else(|| "curl не открыл поток вывода".to_owned())
        .and_then(|pipe| read_limited(pipe, limit));
    if response.is_err() {
        let _ = child.kill();
    }
    if child.wait().is_ok_and(|status| status.success()) {
        return response;
    }
    Err(format!("Не удалось скачать ({ureq_err})"))
}

/// Exact map file entry from LucaFontanot/dbd-map-overlay `images.json` or live `hens333.com/callouts`
#[derive(Debug, Clone)]
pub struct MapEntry {
    pub file_path: String, // e.g. "maps/Hens333/The MacMillan Estate/Coal Tower.webp"
    pub source_url: Option<String>, // Direct image URL when sourced from hens333.com/callouts
    pub md5: Option<String>,
    pub creator: String,
    pub realm: String,
    pub name_en: String,
    pub name_ru: String,
    pub realm_ru: String,
    realm_names: Vec<String>,
    pub all_names: Vec<String>,
}

impl MapEntry {
    /// Unified revision token for cache / hot-reload checks (MD5 for LucaFontanot, asset URL for hens333.com).
    pub fn revision_tag(&self) -> Option<String> {
        self.md5.clone().or_else(|| self.source_url.clone())
    }

    pub fn same_map(&self, other: &Self) -> bool {
        self.file_path == other.file_path
            || (fold(&self.realm_ru) == fold(&other.realm_ru)
                && (fold(self.scheme_map_name()) == fold(other.scheme_map_name())
                    || (!self.name_ru.is_empty()
                        && fold(&self.name_ru) == fold(&other.name_ru))))
    }

    fn scheme_map_name(&self) -> &str {
        strip_suffix(&self.name_en)
    }

    pub fn display_title(&self) -> String {
        if self.name_ru.is_empty() || self.name_ru.eq_ignore_ascii_case(&self.name_en) {
            self.name_en.clone()
        } else {
            format!("{} / {}", self.name_en, self.name_ru)
        }
    }

    pub fn display_title_for(&self, lang: crate::config::UiLang) -> String {
        if lang.is_en() {
            self.name_en.clone()
        } else {
            self.display_title()
        }
    }

    #[allow(dead_code)]
    pub fn overlay_title(&self) -> String {
        self.overlay_title_for(crate::config::UiLang::Ru)
    }

    pub fn overlay_title_for(&self, lang: crate::config::UiLang) -> String {
        if lang.is_en() {
            return self.name_en.clone();
        }
        let base = if self.name_ru.is_empty() {
            self.name_en.clone()
        } else {
            self.name_ru.clone()
        };
        let low = self.name_en.to_ascii_lowercase();
        if low.contains("upper floor") && !base.to_lowercase().contains("верхн") && !base.to_ascii_lowercase().contains("upper") {
            format!("{} (Верхний этаж)", base)
        } else if low.contains("lower floor") && !base.to_lowercase().contains("нижн") && !base.to_ascii_lowercase().contains("lower") {
            format!("{} (Нижний этаж)", base)
        } else {
            base
        }
    }
}

#[derive(Deserialize)]
struct MapNamesRoot {
    realms: Vec<RealmJson>,
}

#[derive(Deserialize)]
struct RealmJson {
    key: String,
    #[serde(default)]
    names: HashMap<String, String>,
    maps: Vec<MapJson>,
}

#[derive(Deserialize)]
struct MapJson {
    key: String,
    names: HashMap<String, String>,
}

#[derive(Deserialize)]
struct ImagesIndexItem {
    #[serde(rename = "filePath")]
    file_path: Option<String>,
    md5: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, Deserialize)]
pub struct HensCalloutEntry {
    pub realm: String,
    pub name: String,
    #[serde(rename = "classicUrl")]
    pub classic_url: String,
    #[serde(rename = "darkUrl", default, skip_serializing_if = "Option::is_none")]
    pub dark_url: Option<String>,
}

pub struct RemoteMapSources {
    pub luca_json: Option<String>,
    pub hens_items: Option<Vec<HensCalloutEntry>>,
}

#[derive(Clone)]
struct NameTranslation {
    key: String,
    realm: String,
    ru: String,
    realm_ru: String,
    realm_names: Vec<String>,
    all_names: Vec<String>,
    compact_realm_no_the: String,
    compact_key_no_the: String,
}

#[derive(Clone)]
pub struct MapCatalog {
    pub entries: Vec<MapEntry>,
    pub creators: Vec<String>,
    pub cached_counts: HashMap<String, usize>,
    translations: Vec<NameTranslation>,
    hens_callouts: Vec<HensCalloutEntry>,
    pub status: String,
}

impl ImagesIndexItem {
    fn map_path(&self) -> Option<(String, String, String, String)> {
        let fp = self.file_path.as_deref()?.replace('\\', "/");
        let parts: Vec<_> = fp.split('/').collect();
        if parts.len() < 4 || parts[0] != "maps" || parts.iter().any(|p| matches!(*p, "" | ".." | ".")) {
            return None;
        }
        let path = Path::new(parts.last()?);
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif" | "apng") { return None; }
        let stem = path.file_stem()?.to_str()?.to_owned();
        let creator = parts[1].to_owned();
        let realm = parts[2].to_owned();
        Some((fp, creator, realm, stem))
    }
}

impl MapCatalog {
    pub fn load(root: &Path) -> Self {
        let mut translations = Vec::new();
        let local = read_json_file(&root.join("assets/data/map_names.json"));
        let parsed = local.as_deref().and_then(|text| serde_json::from_str::<MapNamesRoot>(text).ok())
            .filter(|info| info.realms.iter().any(|realm| !realm.maps.is_empty()))
            .or_else(|| serde_json::from_str::<MapNamesRoot>(EMBEDDED_MAP_NAMES).ok());
        if let Some(parsed) = parsed {
            for realm in parsed.realms {
                let realm_ru = realm.names.get("ru").cloned().unwrap_or_else(|| realm.key.clone());
                let mut realm_names: Vec<_> = realm.names.into_values().collect();
                if !realm_names.contains(&realm.key) {
                    realm_names.push(realm.key.clone());
                }
                for m in realm.maps {
                    let en = m.names.get("en").cloned().unwrap_or_else(|| m.key.clone());
                    let mut ru = m.names.get("ru").cloned().unwrap_or_else(|| en.clone());
                    if m.key == "Gas Heaven" && ru == en {
                        ru = "Газовый рай".into();
                    }
                    let mut all_names: Vec<String> = m.names.values().cloned().collect();
                    if !all_names.contains(&ru) {
                        all_names.push(ru.clone());
                    }
                    let compact_realm_no_the = compact(&realm.key).replace("the", "");
                    let compact_key_no_the = compact(&m.key).replace("the", "");
                    translations.push(NameTranslation {
                        key: m.key,
                        realm: realm.key.clone(),
                        ru,
                        realm_ru: realm_ru.clone(),
                        realm_names: realm_names.clone(),
                        all_names,
                        compact_realm_no_the,
                        compact_key_no_the,
                    });
                }
            }
        }

        let mut cat = Self {
            entries: Vec::new(),
            creators: Vec::new(),
            cached_counts: HashMap::new(),
            translations,
            hens_callouts: Vec::new(),
            status: String::new(),
        };

        // Load cached remote images.json first, falling back cleanly to disk/embedded if cached JSON is corrupt!
        let cached = Config::app_dir().join("images.json");
        if let Some(raw_cached) = read_json_file(&cached) {
            cat.apply_images_index_json(&raw_cached);
        }
        if cat.entries.is_empty() {
            if let Some(raw_disk) = read_json_file(&root.join("assets/data/images.json")) {
                cat.apply_images_index_json(&raw_disk);
            }
        }
        if cat.entries.is_empty() {
            cat.apply_images_index_json(EMBEDDED_IMAGES_INDEX);
        }

        // Merge cached or embedded hens333.com callouts (adds brand-new maps like Hartshorne Mall + Hens333 Dark).
        let hens_cached = Config::app_dir().join("hens_callouts.json");
        let hens_items = read_json_file(&hens_cached)
            .and_then(|raw| serde_json::from_str::<Vec<HensCalloutEntry>>(&raw).ok())
            .filter(|items| !items.is_empty())
            .or_else(|| {
                read_json_file(&root.join("assets/data/hens_callouts.json"))
                    .and_then(|raw| serde_json::from_str::<Vec<HensCalloutEntry>>(&raw).ok())
                    .filter(|items| !items.is_empty())
            })
            .or_else(|| serde_json::from_str::<Vec<HensCalloutEntry>>(EMBEDDED_HENS_CALLOUTS).ok())
            .unwrap_or_default();
        if !hens_items.is_empty() {
            cat.apply_hens_callouts(&hens_items);
        }
        cat
    }

    pub fn fetch_remote_sources() -> Result<RemoteMapSources, String> {
        let luca = Self::fetch_remote_index_json();
        let hens = Self::fetch_remote_hens_callouts();
        match (luca, hens) {
            (Ok(luca_json), Ok(hens_items)) => Ok(RemoteMapSources {
                luca_json: Some(luca_json),
                hens_items: Some(hens_items),
            }),
            (Ok(luca_json), Err(_)) => Ok(RemoteMapSources {
                luca_json: Some(luca_json),
                hens_items: None,
            }),
            (Err(_), Ok(hens_items)) => Ok(RemoteMapSources {
                luca_json: None,
                hens_items: Some(hens_items),
            }),
            (Err(e_luca), Err(e_hens)) => Err(format!("GitHub: {e_luca}; hens333.com: {e_hens}")),
        }
    }

    pub fn fetch_remote_hens_callouts() -> Result<Vec<HensCalloutEntry>, String> {
        let cache = Config::app_dir().join("hens_callouts.json");
        let bytes = http_get_bytes(HENS_CALLOUTS_URL, MAX_INDEX_BYTES)?;
        let html = String::from_utf8(bytes).map_err(|e| format!("UTF-8 error: {e}"))?;
        let items = parse_hens_callouts_html(&html);
        if items.len() < 20 {
            return Err("Не удалось разобрать список карт hens333.com".into());
        }
        let json = serde_json::to_string(&items).map_err(|e| e.to_string())?;
        let dir = Config::app_dir();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        std::io::Write::write_all(&mut tmp, json.as_bytes()).map_err(|e| e.to_string())?;
        tmp.persist(cache).map_err(|e| e.to_string())?;
        Ok(items)
    }

    pub fn apply_remote_sources(&mut self, sources: &RemoteMapSources) {
        if let Some(ref json) = sources.luca_json {
            self.apply_images_index_json(json);
            let hens = sources.hens_items.clone().unwrap_or_else(|| self.hens_callouts.clone());
            if !hens.is_empty() {
                self.apply_hens_callouts(&hens);
            }
        } else if let Some(ref hens) = sources.hens_items {
            self.apply_hens_callouts(hens);
        }
    }

    pub fn fetch_remote_index_json() -> Result<String, String> {
        let cache = Config::app_dir().join("images.json");
        let url = format!("{}images.json", IMAGES_BASE);
        let bytes = http_get_bytes(&url, MAX_INDEX_BYTES)?;
        let s = String::from_utf8(bytes).map_err(|e| format!("UTF-8 error: {e}"))?;
        // Validate JSON structure BEFORE overwriting local cache so a proxy/HTML error page never bricks the catalog!
        let parsed = serde_json::from_str::<Vec<ImagesIndexItem>>(&s)
            .map_err(|e| format!("Некорректный JSON индекса карт: {e}"))?;
        if !parsed.into_iter().any(|item| item.map_path().is_some()) {
            return Err("В индексе нет поддерживаемых схем карт".into());
        }
        let dir = Config::app_dir();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        std::io::Write::write_all(&mut tmp, s.as_bytes()).map_err(|e| e.to_string())?;
        tmp.persist(cache).map_err(|e| e.to_string())?;
        Ok(s)
    }

    pub fn apply_images_index_json(&mut self, json: &str) {
        let Ok(items) = serde_json::from_str::<Vec<ImagesIndexItem>>(json) else { return };
        let mut entries = Vec::new();
        let mut creators = Vec::new();

        for item in items {
            let Some((fp, creator, realm, file_stem)) = item.map_path() else { continue };
            if !creators.contains(&creator) {
                creators.push(creator.clone());
            }

            let tr = self.find_translation(&realm, &file_stem);
            let name_ru = tr.map(|t| t.ru.clone()).unwrap_or_default();
            let realm_ru = tr.map(|t| t.realm_ru.clone()).unwrap_or_else(|| realm.clone());
            let mut realm_names = tr.map(|t| t.realm_names.clone()).unwrap_or_default();
            if !realm_names.contains(&realm) {
                realm_names.push(realm.clone());
            }
            let mut all_names = tr.map(|t| t.all_names.clone()).unwrap_or_default();
            if !all_names.contains(&file_stem) {
                all_names.push(file_stem.clone());
            }

            entries.push(MapEntry {
                file_path: fp,
                source_url: None,
                md5: item.md5.filter(|hash| hash.len() == 32 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
                    .map(|hash| hash.to_ascii_lowercase()),
                creator,
                realm,
                name_en: file_stem,
                name_ru,
                realm_ru,
                realm_names,
                all_names,
            });
        }

        if entries.is_empty() {
            return;
        }
        sort_creators(&mut creators);
        entries.sort_by(|a, b| {
            a.creator
                .cmp(&b.creator)
                .then(a.realm.cmp(&b.realm))
                .then(a.name_en.cmp(&b.name_en))
        });

        self.creators = creators;
        self.entries = entries;
        self.refresh_cached_counts();
        self.status = format!(
            "LucaFontanot/dbd-map-overlay: {} схем, {} авторов",
            self.entries.len(),
            self.creators.len()
        );
    }

    fn canonical_map_key(&self, realm: &str, name: &str) -> String {
        if let Some(tr) = self.find_translation(realm, name) {
            compact(&tr.key)
        } else {
            compact(strip_suffix(name))
        }
    }

    /// Merges live schemes from `https://hens333.com/callouts`:
    /// 1) Any map not yet present under `Hens333` in LucaFontanot's index (e.g. Hartshorne Mall or new chapters)
    ///    is added directly into `Hens333` so auto-detect & manual selection pick it up immediately.
    /// 2) All maps from `hens333.com` are also exposed under `Hens333 (Dark)` using the dark style (falling back to classic).
    pub fn apply_hens_callouts(&mut self, items: &[HensCalloutEntry]) {
        if items.is_empty() {
            return;
        }
        self.hens_callouts = items.to_vec();
        // Remove any previously merged hens333.com-direct entries so repeated refreshes stay idempotent.
        self.entries.retain(|e| e.source_url.is_none());

        let mut existing_hens: std::collections::HashSet<String> = self
            .entries
            .iter()
            .filter(|e| e.creator == "Hens333")
            .map(|e| self.canonical_map_key(&e.realm, &e.name_en))
            .collect();

        let make_entry = |creator: &str, realm: &str, name: &str, url: &str| -> MapEntry {
            let tr = self.find_translation(realm, name);
            let name_ru = tr.map(|t| t.ru.clone()).unwrap_or_default();
            let realm_ru = tr.map(|t| t.realm_ru.clone()).unwrap_or_else(|| realm.to_string());
            let mut realm_names = tr.map(|t| t.realm_names.clone()).unwrap_or_default();
            if !realm_names.iter().any(|r| r.eq_ignore_ascii_case(realm)) {
                realm_names.push(realm.to_string());
            }
            let mut all_names = tr.map(|t| t.all_names.clone()).unwrap_or_default();
            if !all_names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
                all_names.push(name.to_string());
            }
            let file_path = format!(
                "maps/{}/{}/{}.webp",
                creator,
                sanitize_path_segment(realm),
                sanitize_path_segment(name)
            );
            MapEntry {
                file_path,
                source_url: Some(url.to_string()),
                md5: None,
                creator: creator.to_string(),
                realm: realm.to_string(),
                name_en: name.to_string(),
                name_ru,
                realm_ru,
                realm_names,
                all_names,
            }
        };

        let mut added_dark: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut new_entries: Vec<MapEntry> = Vec::new();
        for item in items {
            if !is_valid_hens_url(&item.classic_url) || item.realm.trim().is_empty() || item.name.trim().is_empty() {
                continue;
            }
            let key = self.canonical_map_key(&item.realm, &item.name);
            if existing_hens.insert(key.clone()) {
                new_entries.push(make_entry("Hens333", &item.realm, &item.name, &item.classic_url));
            }
            if added_dark.insert(key) {
                let dark_url = item
                    .dark_url
                    .as_deref()
                    .filter(|u| is_valid_hens_url(u))
                    .unwrap_or(&item.classic_url);
                new_entries.push(make_entry("Hens333 (Dark)", &item.realm, &item.name, dark_url));
            }
        }
        self.entries.extend(new_entries);

        let mut creators: Vec<String> = Vec::new();
        for e in &self.entries {
            if !creators.contains(&e.creator) {
                creators.push(e.creator.clone());
            }
        }
        sort_creators(&mut creators);
        self.entries.sort_by(|a, b| {
            a.creator
                .cmp(&b.creator)
                .then(a.realm.cmp(&b.realm))
                .then(a.name_en.cmp(&b.name_en))
        });
        self.creators = creators;
        self.refresh_cached_counts();
        self.status = format!(
            "LucaFontanot + hens333.com: {} схем, {} авторов",
            self.entries.len(),
            self.creators.len()
        );
    }

    pub fn refresh_cached_counts(&mut self) {
        let mut counts = HashMap::new();
        let cache_dir = Config::app_dir().join("maps");
        let mut valid_files = std::collections::HashSet::new();
        if let Ok(rd) = std::fs::read_dir(&cache_dir) {
            for entry in rd.flatten() {
                let Ok(meta) = entry.metadata() else { continue };
                if !meta.is_file() || meta.len() < 12 || meta.len() > MAX_MAP_BYTES as u64 {
                    continue;
                }
                let path = entry.path();
                let Ok(mut f) = std::fs::File::open(&path) else { continue };
                let mut hdr = [0u8; 12];
                if std::io::Read::read_exact(&mut f, &mut hdr).is_err() {
                    continue;
                }
                let valid_magic = hdr.starts_with(b"\x89PNG\r\n\x1a\n")
                    || (&hdr[..4] == b"RIFF" && &hdr[8..12] == b"WEBP")
                    || hdr.starts_with(b"GIF87a")
                    || hdr.starts_with(b"GIF89a")
                    || hdr.starts_with(&[0xFF, 0xD8, 0xFF])
                    || hdr.starts_with(b"BM");
                if valid_magic {
                    if let Some(name) = entry.file_name().to_str() {
                        valid_files.insert(name.to_owned());
                    }
                }
            }
        }
        if !valid_files.is_empty() {
            for e in &self.entries {
                let safe: String = e
                    .file_path
                    .chars()
                    .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' })
                    .collect();
                if valid_files.contains(&safe) {
                    *counts.entry(e.creator.clone()).or_insert(0) += 1;
                }
            }
        }
        self.cached_counts = counts;
    }

    pub fn find_same_map_for_creator(&self, current_fp: &str, new_creator: &str) -> Option<&MapEntry> {
        let cur = self.by_file_path(current_fp)?;
        let target_key = compact(strip_suffix(&cur.name_en));
        self.entries.iter()
            .filter(|e| e.creator == new_creator)
            .filter(|e| compact(strip_suffix(&e.name_en)) == target_key
                || (!cur.name_ru.is_empty() && e.name_ru == cur.name_ru && e.realm_ru == cur.realm_ru))
            .min_by_key(|e| (e.name_en != cur.name_en, levenshtein(&e.name_en, &cur.name_en)))
    }

    fn find_translation(&self, realm: &str, file_stem: &str) -> Option<&NameTranslation> {
        let fr = compact(realm).replace("the", "");
        let raw_ff = compact(strip_suffix(file_stem)).replace("the", "");
        // Handle known creator filename quirks (e.g. swapped realm/map for Crotus Prenn, Raccoon City East/West)
        let ff = if raw_ff == "crotusprennasylum" && fr.contains("disturbedward") {
            "disturbedward".to_string()
        } else if raw_ff == "raccooncityeast" || raw_ff == "rpdeastwing" {
            "raccooncitypolicestationeastwing".to_string()
        } else if raw_ff == "raccooncitywest" || raw_ff == "rpdwestwing" {
            "raccooncitypolicestationwestwing".to_string()
        } else {
            raw_ff
        };
        let mut best: Option<(usize, &NameTranslation)> = None;
        for t in &self.translations {
            let tr = t.compact_realm_no_the.as_str();
            let realm_ok = tr == fr
                || tr.contains(&fr)
                || fr.contains(tr)
                || levenshtein(tr, &fr) <= 3
                || (fr.contains("disturbedward") && tr.contains("crotusprenn"));
            let tk = t.compact_key_no_the.as_str();
            let mut d = if tk == ff {
                0
            } else if ff.len() >= 5 && (tk.contains(&ff) || ff.contains(tk)) {
                1
            } else {
                levenshtein(tk, &ff)
            };
            if !realm_ok {
                d += 4;
            }
            if best.map(|b| d < b.0).unwrap_or(true) {
                best = Some((d, t));
            }
        }
        let allowed = (ff.len() / 4).max(2);
        best.filter(|(d, _)| *d <= allowed).map(|(_, t)| t)
    }

    pub fn by_file_path(&self, file_path: &str) -> Option<&MapEntry> {
        self.entries.iter().find(|e| e.file_path == file_path)
    }

    pub fn count_for_creator(&self, creator: &str) -> usize {
        self.entries.iter().filter(|e| e.creator == creator).count()
    }

    #[allow(dead_code)]
    pub fn cached_count_for_creator(&self, creator: &str) -> usize {
        self.entries
            .iter()
            .filter(|e| e.creator == creator && Self::is_map_cached(&e.file_path))
            .count()
    }

    pub fn entries_for_creator(&self, creator: &str) -> Vec<MapEntry> {
        self.entries
            .iter()
            .filter(|e| e.creator == creator)
            .cloned()
            .collect()
    }

    pub fn cache_path_for(rel_path: &str) -> PathBuf {
        let cache_dir = Config::app_dir().join("maps");
        let safe: String = rel_path
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' })
            .collect();
        cache_dir.join(safe)
    }

    pub fn is_map_cached(rel_path: &str) -> bool {
        let local = Self::cache_path_for(rel_path);
        std::fs::metadata(&local).is_ok_and(|meta| meta.is_file() && meta.len() <= MAX_MAP_BYTES as u64)
            && image::ImageReader::open(local)
                .and_then(image::ImageReader::with_guessed_format)
                .is_ok_and(|reader| reader.into_dimensions().is_ok())
    }

    /// An exact map-name match can still identify a map absent from the image index.
    pub fn match_ocr_name(&self, lines: &[String]) -> Option<&str> {
        let lines: Vec<_> = lines.iter().map(|line| fold(line)).filter(|line| !line.is_empty()).collect();
        let joined: Vec<_> = lines.windows(2).map(|pair| format!("{} {}", pair[0], pair[1])).collect();
        self.translations.iter().find_map(|map| {
            map.all_names.iter().map(|name| fold(name))
                .any(|name| lines.contains(&name) || joined.contains(&name))
                .then_some(map.key.as_str())
        })
    }

    pub fn unschematized_maps_matching(&self, query: &str) -> Vec<String> {
        let query = fold(query);
        if query.is_empty() {
            return Vec::new();
        }
        self.translations.iter().filter(|map| {
            map.all_names.iter().any(|name| fold(name).contains(&query))
                && !self.entries.iter().any(|entry| {
                    entry.all_names.iter().any(|name| map.all_names.contains(name))
                })
        }).map(|map| {
            if map.ru == map.key { map.key.clone() } else { format!("{} / {}", map.key, map.ru) }
        }).collect()
    }

    /// Best matching entry for OCR lines filtered by `allowed_creators` (empty = all creators).
    /// Prefers `preferred_creator` when allowed, falls back to Hens333/any allowed creator.
    pub fn match_ocr_filtered(
        &self,
        lines: &[String],
        preferred_creator: &str,
        allowed_creators: &[String],
    ) -> Option<&MapEntry> {
        let folded: Vec<String> = lines
            .iter()
            .map(|l| fold(l))
            .filter(|f| f.chars().count() >= 3)
            .collect();
        if folded.is_empty() {
            return None;
        }
        let joined = folded.join(" ");
        let joined_padded = format!(" {} ", joined);
        let joined_compact = joined.replace(' ', "");
        let has_gideon_realm = joined.contains("гидеон")
            || joined.contains("мясокомбинат")
            || joined.contains("gideon")
            || joined.contains("meat plant");
        let mut best: Option<(i32, &MapEntry)> = None;
        for e in &self.entries {
            if !allowed_creators.is_empty() && !allowed_creators.iter().any(|c| c == &e.creator) {
                continue;
            }
            let creator_bonus = if e.creator == preferred_creator {
                35
            } else if e.creator == "Hens333" {
                12
            } else {
                0
            };
            // Gideon Meat Plant is a single-map realm ("The Game" / "Игра"), so recognizing the
            // distinctive realm banner ("МЯСОКОМБИНАТ ГИДЕОН" / "GIDEON MEAT PLANT") uniquely identifies it!
            if has_gideon_realm && e.realm.to_ascii_lowercase().contains("gideon") {
                let sc = 115 + creator_bonus;
                if best.map(|b| sc > b.0).unwrap_or(true) {
                    best = Some((sc, e));
                }
            }
            for name in &e.all_names {
                let nf = fold(name);
                let nchars = nf.chars().count();
                if nchars < 4 {
                    continue;
                }
                // Guard short/ambiguous map titles ("игра", "the game", "le jeu") against loading tips like
                // "играть", "выиграть", "during the game": require standalone exact line OR Gideon realm text!
                let is_ambiguous_game = matches!(
                    nf.as_str(),
                    "игра" | "the game" | "le jeu" | "das spiel" | "el juego"
                );
                if is_ambiguous_game {
                    let exact_line = folded.iter().any(|l| l == &nf);
                    if !(exact_line || has_gideon_realm) {
                        continue;
                    }
                }
                let nf_padded = format!(" {} ", nf);
                let nf_compact = nf.replace(' ', "");
                let whole_phrase_hit = joined_padded.contains(&nf_padded)
                    || (nf_compact.chars().count() >= 8 && joined_compact.contains(&nf_compact));
                if whole_phrase_hit {
                    let sc = 120 + (nchars as i32 * 2) + creator_bonus;
                    if best.map(|b| sc > b.0).unwrap_or(true) {
                        best = Some((sc, e));
                    }
                } else if nchars >= 6 {
                    // Only allow Levenshtein fuzzy match on non-trivial names (>= 6 chars) so "игру"/"игре" never match!
                    for line in &folded {
                        let d = levenshtein(line, &nf);
                        let max_d = (nchars / 4).clamp(1, 3);
                        if d <= max_d {
                            let sc = 85 - (d as i32 * 16) + (nchars as i32) + creator_bonus;
                            if best.map(|b| sc > b.0).unwrap_or(true) {
                                best = Some((sc, e));
                            }
                        }
                    }
                }
            }
        }
        best.map(|(_, e)| e)
    }

    #[cfg(test)]
    pub fn match_ocr(&self, lines: &[String], preferred_creator: &str) -> Option<&MapEntry> {
        self.match_ocr_filtered(lines, preferred_creator, &[])
    }

    pub fn match_tab_map_name(&self, lines: &[String]) -> Option<&str> {
        let mut best: Option<&str> = None;
        for line in tab_map_lines(lines) {
            let best_for_line = self.translations.iter().filter_map(|map| {
                let dist = map.realm_names.iter()
                    .filter_map(|realm| tab_map_title(&line, realm, &map.all_names).map(|(_, d)| d))
                    .min()?;
                Some((dist, map.key.as_str()))
            }).min_by_key(|(dist, _)| *dist);
            let Some((min_dist, key)) = best_for_line else { continue };
            // Reject ambiguous single-line ties between two different maps at the same edit distance.
            let tie = self.translations.iter().any(|map| {
                map.key.as_str() != key
                    && map.realm_names.iter().any(|realm| {
                        tab_map_title(&line, realm, &map.all_names)
                            .is_some_and(|(_, d)| d == min_dist)
                    })
            });
            if tie || best.is_some_and(|prev| prev != key) {
                return None;
            }
            best = Some(key);
        }
        best
    }

    pub fn match_intro_realm(&self, lines: &[String], preferred: &str, allowed: &[String]) -> Option<&MapEntry> {
        let aliases: Vec<_> = tab_map_lines(lines).iter().map(|line| compact(line)).collect();
        let mut maps = self.translations.iter().filter(|map| {
            map.realm_names.iter().any(|realm| aliases.contains(&compact(realm)))
        });
        let map = maps.next()?;
        if maps.next().is_some() {
            return None;
        }
        self.match_tab_map(&[format!("{} - {}", map.realm, map.key)], preferred, allowed)
    }

    /// The Tab footer contains the whole realm and map name. OCR can drop the dash,
    /// append variation numerals (I..V), drop diacritics, or introduce 1-2 character typos.
    pub fn match_tab_map(&self, lines: &[String], preferred: &str, allowed: &[String]) -> Option<&MapEntry> {
        let mut best: Option<&MapEntry> = None;
        for line in tab_map_lines(lines) {
            let candidates: Vec<_> = self.entries.iter().filter_map(|entry| {
                if !allowed.is_empty() && !allowed.contains(&entry.creator) {
                    return None;
                }
                let (title, dist) = entry.realm_names.iter()
                    .filter_map(|realm| tab_map_title(&line, realm, &entry.all_names))
                    .min_by_key(|(_, d)| *d)?;
                Some((entry, title, dist))
            }).collect();
            let Some(&(entry, _, min_dist)) = candidates.iter().min_by_key(|(entry, title, dist)| {
                (
                    *dist,
                    entry.creator != preferred,
                    entry.creator != "Hens333",
                    fold(entry.scheme_map_name()) != *title && fold(&entry.name_ru) != *title,
                    entry.name_en.contains("Floor"),
                )
            }) else { continue };
            if candidates.iter().any(|(other, _, dist)| *dist == min_dist && !other.same_map(entry)) {
                return None;
            }
            if best.is_some_and(|previous| !entry.same_map(previous)) {
                return None;
            }
            best = Some(entry);
        }
        best
    }

    pub fn download_or_cached_map(entry: &MapEntry) -> Result<(MapPicture, Option<String>), String> {
        let local = Self::cache_path_for(&entry.file_path);
        if let Some(ref url) = entry.source_url {
            return load_cached_url_image(&local, url, || {
                if let Some(full) = hens_full_res_url(url) {
                    if let Ok(bytes) = http_get_bytes(&full, MAX_MAP_BYTES) {
                        return Ok(bytes);
                    }
                }
                http_get_bytes(url, MAX_MAP_BYTES)
            });
        }
        load_cached_image(&local, entry.md5.as_deref(), || {
            http_get_bytes(&format!("{}{}", IMAGES_BASE, url_encode_path(&entry.file_path)), MAX_MAP_BYTES)
        })
    }
}

fn sort_creators(creators: &mut Vec<String>) {
    let rank = |name: &str| match name {
        "Hens333" => 0u8,
        "Hens333 (Dark)" => 1u8,
        _ => 2u8,
    };
    creators.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.cmp(b)));
}

fn is_valid_hens_url(url: &str) -> bool {
    if !url.starts_with("https://hens333.com/") {
        return false;
    }
    let path = url.split('?').next().unwrap_or(url).to_ascii_lowercase();
    path.ends_with(".webp")
        || path.ends_with(".png")
        || path.ends_with(".jpg")
        || path.ends_with(".jpeg")
        || path.ends_with(".gif")
}

fn sanitize_path_segment(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .filter(|&c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        "Unknown".into()
    } else {
        trimmed.to_string()
    }
}

/// Astro's `/callouts` grid serves optimized `/_astro/<slug>.<8-char-hash>_<variant>.webp`,
/// while the full-resolution original sits at `/_astro/<slug>.<8-char-hash>.webp`.
fn hens_full_res_url(url: &str) -> Option<String> {
    let marker = "/_astro/";
    let idx = url.find(marker)?;
    let prefix = &url[..idx + marker.len()];
    let file = &url[idx + marker.len()..];
    let dot_ext = file.rfind('.')?;
    let ext = &file[dot_ext..];
    let stem = &file[..dot_ext];
    let dot_hash = stem.rfind('.')?;
    let slug = &stem[..dot_hash];
    let hash_part = &stem[dot_hash + 1..];
    let bytes = hash_part.as_bytes();
    if bytes.len() > 9 && bytes[8] == b'_' {
        return Some(format!("{prefix}{slug}.{}{ext}", &hash_part[..8]));
    }
    None
}

fn decode_html_entities(s: &str) -> String {
    let mut out = s
        .replace("&amp;", "&")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&apos;", "'")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ");
    // Collapse any repeated whitespace
    out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    out
}

fn extract_attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=\"");
    let start = tag.find(&needle)? + needle.len();
    let rest = &tag[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

/// Extracts top-level text inside `<h2>...</h2>`, ignoring any nested `<span>...</span>` elements
/// (such as `.tick` and `.realm-count` which itself can contain `<span data-variation>+5 old</span>`).
fn extract_h2_realm_text(h2_inner: &str) -> String {
    let mut text = String::new();
    let mut rest = h2_inner;
    let mut span_depth = 0u32;
    while !rest.is_empty() {
        if let Some(lt) = rest.find('<') {
            if span_depth == 0 {
                text.push_str(&rest[..lt]);
            }
            rest = &rest[lt..];
            let Some(gt) = rest.find('>') else { break };
            let tag = &rest[1..gt];
            let lower = tag.trim_start().to_ascii_lowercase();
            if lower.starts_with("span") {
                span_depth = span_depth.saturating_add(1);
            } else if lower.starts_with("/span") {
                span_depth = span_depth.saturating_sub(1);
            }
            rest = &rest[gt + 1..];
        } else {
            if span_depth == 0 {
                text.push_str(rest);
            }
            break;
        }
    }
    decode_html_entities(&text)
}

/// Parses static `https://hens333.com/callouts` HTML into structured realm/map entries
/// (classic & dark styles, automatically skipping retired `data-variation` maps).
pub fn parse_hens_callouts_html(html: &str) -> Vec<HensCalloutEntry> {
    let mut out = Vec::new();
    for section_tail in html.split("<section class=\"realm\"").skip(1) {
        let Some(sec_end) = section_tail.find("</section>") else { continue };
        let sec = &section_tail[..sec_end];
        let Some(h2_start) = sec.find("<h2") else { continue };
        let h2_tail = &sec[h2_start..];
        let Some(h2_open_end) = h2_tail.find('>') else { continue };
        let Some(h2_close) = h2_tail.find("</h2>") else { continue };
        if h2_close <= h2_open_end {
            continue;
        }
        let realm = extract_h2_realm_text(&h2_tail[h2_open_end + 1..h2_close]);
        if realm.is_empty() {
            continue;
        }

        for li_tail in sec.split("<li ").skip(1) {
            let Some(li_open_end) = li_tail.find('>') else { continue };
            let li_attrs = &li_tail[..li_open_end];
            if li_attrs.contains("data-variation") {
                continue;
            }
            let Some(li_close) = li_tail.find("</li>") else { continue };
            if li_close <= li_open_end {
                continue;
            }
            let body = &li_tail[li_open_end + 1..li_close];

            let name = body
                .find("class=\"map-name\"")
                .and_then(|pos| {
                    let tail = &body[pos..];
                    let open = tail.find('>')?;
                    let close = tail[open + 1..].find("</span>")?;
                    Some(decode_html_entities(&tail[open + 1..open + 1 + close]))
                })
                .unwrap_or_default();
            if name.is_empty() {
                continue;
            }

            let mut classic_url: Option<String> = None;
            let mut dark_url: Option<String> = None;
            for img_tail in body.split("<img ").skip(1) {
                let Some(img_end) = img_tail.find('>') else { continue };
                let img_attrs = &img_tail[..img_end];
                let Some(raw_src) = extract_attr(img_attrs, "src") else { continue };
                let abs_url = if raw_src.starts_with('/') {
                    format!("{HENS_CALLOUTS_BASE}{raw_src}")
                } else {
                    raw_src.to_string()
                };
                if !is_valid_hens_url(&abs_url) {
                    continue;
                }
                match extract_attr(img_attrs, "data-style") {
                    Some("classic") => classic_url = Some(abs_url),
                    Some("dark") => dark_url = Some(abs_url),
                    None if classic_url.is_none() => classic_url = Some(abs_url),
                    _ => {}
                }
            }

            if let Some(classic) = classic_url {
                let dark = dark_url.filter(|d| d != &classic);
                out.push(HensCalloutEntry {
                    realm: realm.clone(),
                    name,
                    classic_url: classic,
                    dark_url: dark,
                });
            }
        }
    }
    out
}

fn read_json_file(path: &Path) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    String::from_utf8(read_limited(file, MAX_INDEX_BYTES).ok()?).ok()
}

fn tab_map_lines(lines: &[String]) -> Vec<String> {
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

fn split_tab_realm_and_title(line: &str, realm: &str) -> Option<(String, usize)> {
    let line = line.strip_prefix("the ").unwrap_or(line);
    if let Some(rest) = line.strip_prefix(realm).and_then(|r| r.strip_prefix(' ')) {
        if !rest.is_empty() {
            return Some((rest.to_string(), 0));
        }
    }
    let lwords: Vec<&str> = line.split_whitespace().collect();
    let rwords: Vec<&str> = realm.split_whitespace().collect();
    if rwords.is_empty() || lwords.len() < 2 {
        return None;
    }
    let realm_compact: String = realm.chars().filter(|c| !c.is_whitespace()).collect();
    let realm_len = realm.chars().count();
    let max_realm_d = if realm_len >= 6 { (realm_len / 6).clamp(1, 2) } else { 0 };
    let min_span = rwords.len().saturating_sub(1).max(1);
    let max_span = rwords.len() + 1;
    let mut best: Option<(String, usize, usize)> = None;
    for start in 0..=1 {
        if start == 1 && lwords[0].chars().count() > 2 {
            continue;
        }
        let rstart = if start == 1 && lwords.get(1) == Some(&"the") { 2 } else { start };
        for span in min_span..=max_span {
            if lwords.len() <= rstart + span {
                continue;
            }
            let cand_realm = lwords[rstart..rstart + span].join(" ");
            let cand_title = lwords[rstart + span..].join(" ");
            if cand_title.is_empty() {
                continue;
            }
            let dist = if cand_realm == realm {
                Some(start)
            } else {
                let cand_compact: String = cand_realm.chars().filter(|c| !c.is_whitespace()).collect();
                if cand_compact == realm_compact {
                    Some(start)
                } else if max_realm_d > 0 {
                    let d = levenshtein(&cand_realm, realm).min(levenshtein(&cand_compact, &realm_compact));
                    (d <= max_realm_d).then_some(d + start)
                } else {
                    None
                }
            };
            if let Some(cost) = dist {
                let span_diff = span.abs_diff(rwords.len());
                if best.as_ref().is_none_or(|(_, bc, bs)| (cost, span_diff) < (*bc, *bs)) {
                    best = Some((cand_title, cost, span_diff));
                }
            }
        }
    }
    best.map(|(title, cost, _)| (title, cost))
}

fn directions_compatible(title: &str, name: &str) -> bool {
    const PAIRS: &[(&str, &str)] = &[
        ("east", "west"),
        ("восточное", "западное"),
        ("este", "oeste"),
        ("ost", "west"),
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

fn tab_map_title(line: &str, realm: &str, names: &[String]) -> Option<(String, usize)> {
    let realm = fold(realm);
    let realm = realm.strip_prefix("the ").unwrap_or(&realm);
    let (title, realm_dist) = split_tab_realm_and_title(line, realm)?;
    let title_base = strip_variation_suffix(&title);
    let title_no_the = title_base.strip_prefix("the ").unwrap_or(title_base);

    let mut best: Option<(String, usize)> = None;
    for raw_name in names {
        let name = fold(raw_name);
        let name_no_the = name.strip_prefix("the ").unwrap_or(&name);
        let cand_dist = if title == name || title_base == name || title_no_the == name_no_the {
            Some(realm_dist)
        } else {
            let anchor = match (realm, name.as_str()) {
                ("silent hill", "midwich elementary school") => Some("midwich"),
                ("сайлент хилл", "начальная школа мидвича") => Some("мидвича"),
                _ => None,
            };
            if let Some(anchor) = anchor.filter(|a| {
                title_base.split_whitespace().any(|word| word == *a)
                    && (name.strip_prefix(title_base).is_some_and(|rest| rest.starts_with(' '))
                        || name.strip_suffix(title_base).is_some_and(|rest| rest.ends_with(' '))
                        || levenshtein(title_base, &name) <= 3)
            }) {
                let _ = anchor;
                Some(realm_dist + 1 + levenshtein(title_base, &name).min(3))
            } else if name_no_the.chars().count() >= 6
                && title_no_the.chars().count() >= 5
                && directions_compatible(title_no_the, name_no_the)
            {
                let max_d = (name_no_the.chars().count() / 6).clamp(1, 2);
                let d = levenshtein(title_no_the, name_no_the);
                (d <= max_d).then_some(realm_dist + d)
            } else {
                None
            }
        };
        if let Some(d) = cand_dist {
            if best.as_ref().is_none_or(|(_, bd)| d < *bd) {
                best = Some((name, d));
            }
        }
    }
    best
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
    let needed = (width / 125).max(4);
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

fn image_md5(bytes: &[u8]) -> Option<String> {
    use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_MD5_ALG_HANDLE};
    let mut checksum = [0; 16];
    u32::try_from(bytes.len()).ok()?;
    // The predefined handle needs no cleanup. MD5 writes exactly 16 bytes.
    unsafe { BCryptHash(BCRYPT_MD5_ALG_HANDLE, None, bytes, &mut checksum) }.is_ok()
        .then(|| checksum.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn load_cached_image(
    local: &Path,
    expected_md5: Option<&str>,
    fetch: impl FnOnce() -> Result<Vec<u8>, String>,
) -> Result<(MapPicture, Option<String>), String> {
    let cached = std::fs::File::open(local).ok()
        .and_then(|file| read_limited(file, MAX_MAP_BYTES).ok()).and_then(|bytes| {
        let img = decode_map(&bytes).ok()?;
        Some((img, expected_md5.and_then(|_| image_md5(&bytes))))
    });
    let cached = match cached {
        Some((img, md5)) if md5.as_deref() == expected_md5 => return Ok((img, md5)),
        stale => stale,
    };
    let refresh = || {
        let bytes = fetch()?;
        let md5 = expected_md5.and_then(|_| image_md5(&bytes));
        if md5.as_deref() != expected_md5 {
            return Err("Контрольная сумма схемы отличается от каталога".into());
        }
        let img = decode_map(&bytes)?;
        let dir = local.parent().ok_or("Не указан каталог кэша")?;
        std::fs::create_dir_all(dir).map_err(|e| format!("Ошибка создания кэша карты: {e}"))?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        std::io::Write::write_all(&mut tmp, &bytes).map_err(|e| format!("Ошибка записи кэша карты: {e}"))?;
        tmp.persist(local).map_err(|e| format!("Ошибка сохранения карты: {e}"))?;
        Ok((img, md5))
    };
    refresh().or_else(|err| cached.ok_or(err))
}

fn url_sidecar_path(local: &Path) -> PathBuf {
    let mut os = local.as_os_str().to_os_string();
    os.push(".url");
    PathBuf::from(os)
}

fn load_cached_url_image(
    local: &Path,
    expected_url: &str,
    fetch: impl FnOnce() -> Result<Vec<u8>, String>,
) -> Result<(MapPicture, Option<String>), String> {
    let sidecar = url_sidecar_path(local);
    let cached_url = std::fs::read_to_string(&sidecar).ok().map(|s| s.trim().to_string());
    let cached = std::fs::File::open(local).ok()
        .and_then(|file| read_limited(file, MAX_MAP_BYTES).ok())
        .and_then(|bytes| decode_map(&bytes).ok().map(|img| (img, cached_url.clone())));
    let cached = match cached {
        Some((img, url)) if url.as_deref() == Some(expected_url) => return Ok((img, url)),
        stale => stale,
    };
    let refresh = || {
        let bytes = fetch()?;
        let img = decode_map(&bytes)?;
        let dir = local.parent().ok_or("Не указан каталог кэша")?;
        std::fs::create_dir_all(dir).map_err(|e| format!("Ошибка создания кэша карты: {e}"))?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        std::io::Write::write_all(&mut tmp, &bytes).map_err(|e| format!("Ошибка записи кэша карты: {e}"))?;
        tmp.persist(local).map_err(|e| format!("Ошибка сохранения карты: {e}"))?;
        let _ = std::fs::write(&sidecar, expected_url.as_bytes());
        Ok((img, Some(expected_url.to_string())))
    };
    refresh().or_else(|err| cached.ok_or(err))
}

fn map_decode_limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    limits
}

pub(crate) fn decode_map(bytes: &[u8]) -> Result<MapPicture, String> {
    use image::codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder};
    use std::io::Cursor;

    let decode = || -> image::ImageResult<MapPicture> {
        let format = image::guess_format(bytes)?;
        match format {
            ImageFormat::Gif => {
                let mut decoder = GifDecoder::new(Cursor::new(bytes))?;
                decoder.set_limits(map_decode_limits())?;
                return MapPicture::from_animation(decoder);
            }
            ImageFormat::WebP => {
                let mut decoder = WebPDecoder::new(Cursor::new(bytes))?;
                decoder.set_limits(map_decode_limits())?;
                if decoder.has_animation() {
                    return MapPicture::from_animation(decoder);
                }
                return Ok(image::DynamicImage::from_decoder(decoder)?.into_rgba8().into());
            }
            ImageFormat::Png => {
                let decoder = PngDecoder::with_limits(Cursor::new(bytes), map_decode_limits())?;
                if decoder.is_apng()? {
                    return MapPicture::from_animation(decoder.apng()?);
                }
                return Ok(image::DynamicImage::from_decoder(decoder)?.into_rgba8().into());
            }
            _ => {}
        }
        let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
        reader.limits(map_decode_limits());
        Ok(reader.decode()?.into_rgba8().into())
    };
    decode().map_err(|e| format!("Ошибка декодирования схемы: {e}"))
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
        "покинуть матч",
        "leave match",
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
        // "НАБЛЮДАТЬ ПРОДОЛЖИТЬ", "[ESC] LEAVE MATCH") WITHOUT matching gameplay tips/sentences
        // like "Continue repairing the generator"!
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

fn compact(s: &str) -> String {
    fold(s).replace(' ', "")
}

fn strip_suffix(s: &str) -> &str {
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

pub fn levenshtein(a: &str, b: &str) -> usize {
    let av: Vec<char> = a.chars().collect();
    let bv: Vec<char> = b.chars().collect();
    if av.is_empty() {
        return bv.len();
    }
    if bv.is_empty() {
        return av.len();
    }
    let mut prev: Vec<usize> = (0..=bv.len()).collect();
    let mut cur = vec![0usize; bv.len() + 1];
    for i in 1..=av.len() {
        cur[0] = i;
        for j in 1..=bv.len() {
            let cost = if av[i - 1] == bv[j - 1] { 0 } else { 1 };
            cur[j] = (cur[j - 1] + 1).min(prev[j] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[bv.len()]
}

#[derive(Clone)]
pub struct MapPicture {
    frames: Arc<[(u64, RgbaImage)]>,
    loop_count: image::metadata::LoopCount,
    started: Instant,
}

impl From<RgbaImage> for MapPicture {
    fn from(image: RgbaImage) -> Self {
        Self {
            frames: Arc::new([(0, image)]),
            loop_count: image::metadata::LoopCount::Infinite,
            started: Instant::now(),
        }
    }
}

impl MapPicture {
    fn from_animation<'a>(decoder: impl AnimationDecoder<'a>) -> image::ImageResult<Self> {
        let loop_count = decoder.loop_count();
        let mut frames = Vec::new();
        let mut end_ms = 0;
        let mut retained_bytes = 0;
        for frame in decoder.into_frames() {
            let frame = frame?;
            let (num, den) = frame.delay().numer_denom_ms();
            end_ms += u64::from(num.div_ceil(den).max(16));
            let rgba = frame.into_buffer();
            // The overlay can draw at most 780 px. Keep only the resolution it can use.
            let rgba = if rgba.width().max(rgba.height()) > 780 {
                image::DynamicImage::ImageRgba8(rgba).resize(780, 780, image::imageops::FilterType::Triangle).into_rgba8()
            } else {
                rgba
            };
            retained_bytes += rgba.as_raw().len();
            if frames.len() >= 512 || retained_bytes > 96 * 1024 * 1024 {
                return Err(image::ImageError::Limits(image::error::LimitError::from_kind(
                    image::error::LimitErrorKind::InsufficientMemory,
                )));
            }
            frames.push((end_ms, rgba));
        }
        if frames.is_empty() {
            return Err(image::ImageError::Parameter(image::error::ParameterError::from_kind(
                image::error::ParameterErrorKind::NoMoreData,
            )));
        }
        Ok(Self { frames: frames.into(), loop_count, started: Instant::now() })
    }

    pub fn playback(&self, now: Instant) -> (usize, Option<Duration>) {
        self.playback_at(now.saturating_duration_since(self.started).as_millis() as u64)
    }

    fn playback_at(&self, elapsed: u64) -> (usize, Option<Duration>) {
        let last = self.frames.len() - 1;
        if last == 0 { return (0, None); }
        let period = self.frames[last].0;
        if matches!(self.loop_count, image::metadata::LoopCount::Finite(n)
            if elapsed >= period.saturating_mul(u64::from(n.get()))) {
            return (last, None);
        }
        let phase = elapsed % period;
        let frame = self.frames.partition_point(|(end, _)| *end <= phase);
        (frame, Some(Duration::from_millis(self.frames[frame].0 - phase)))
    }

    pub fn frame(&self, index: usize) -> &RgbaImage {
        &self.frames[index].1
    }
}

#[derive(Clone)]
pub struct LoadedMapImage {
    pub file_path: String,
    pub md5: Option<String>,
    pub creator: String,
    pub title: String,
    pub picture: MapPicture,
}

/// Renders the Map Callout overlay with exact 90°/180°/270° rotation and corner-hugging alignment
pub fn render_map_overlay(cfg: &Config, loaded: Option<&LoadedMapImage>, game: Option<crate::capture::WindowRect>, frame: usize) -> (Pixmap, i32, i32) {
    let (gx, gy, sw, sh) = crate::capture::game_bounds(game);
    let (fit_w, fit_h) = (sw.max(16) as u32, sh.max(16) as u32);
    let scale = (cfg.map.scale as f32 / 100.0).clamp(0.4, 2.0).min(fit_w as f32 / 220.0);
    let max_side = (390.0 * scale).round() as u32;
    let title_h = if cfg.map_show_title && fit_h >= 45 {
        ((28.0 * scale).round().max(22.0) as u32).min(fit_h - 16)
    } else { 0 };
    let image_h = fit_h - title_h;

    let (rot_img_opt, rw, rh) = if let Some(img) = loaded {
        let rgba = img.picture.frame(frame);
        let rotated = match cfg.map_rotation {
            90 => std::borrow::Cow::Owned(image::imageops::rotate90(rgba)),
            180 => std::borrow::Cow::Owned(image::imageops::rotate180(rgba)),
            270 => std::borrow::Cow::Owned(image::imageops::rotate270(rgba)),
            _ => std::borrow::Cow::Borrowed(rgba),
        };
        let k = (max_side.min(fit_w) as f32 / rotated.width() as f32)
            .min(max_side.min(image_h) as f32 / rotated.height() as f32);
        let dw = ((rotated.width() as f32 * k).round() as u32).clamp(1, fit_w);
        let dh = ((rotated.height() as f32 * k).round() as u32).clamp(1, image_h);
        let resized = image::imageops::resize(rotated.as_ref(), dw, dh, image::imageops::FilterType::Triangle);
        (Some(resized), dw, dh)
    } else {
        let s = ((320.0 * scale).round() as u32).clamp(1, fit_w.min(image_h));
        (None, s, s)
    };

    let w = rw.max((220.0 * scale).round() as u32);
    let h = rh + title_h;
    let mut pm = Pixmap::new(w.max(16), h.max(16)).unwrap();
    let fb = fonts();

    if let Some(ref img) = rot_img_opt {
        let ox = ((w - img.width()) / 2) as usize;
        let iw = img.width() as usize;
        let ih = img.height() as usize;
        let src_raw = img.as_raw();
        let dst = pm.data_mut();
        for y in 0..ih {
            let srow = &src_raw[y * iw * 4..(y + 1) * iw * 4];
            let drow = &mut dst[(y * w as usize + ox) * 4..(y * w as usize + ox + iw) * 4];
            for (s, d) in srow.chunks_exact(4).zip(drow.chunks_exact_mut(4)) {
                let a = u16::from(s[3]);
                d[0] = ((u16::from(s[0]) * a + 127) / 255) as u8;
                d[1] = ((u16::from(s[1]) * a + 127) / 255) as u8;
                d[2] = ((u16::from(s[2]) * a + 127) / 255) as u8;
                d[3] = s[3];
            }
        }
    } else {
        if cfg.ui_theme.is_glass() {
            crate::overlay::glass_plate(&mut pm, 1.0, 1.0, w as f32 - 2.0, rh as f32 - 2.0, 12.0);
        } else {
            fill_round_rect(&mut pm, 1.0, 1.0, w as f32 - 2.0, rh as f32 - 2.0, 8.0, [14, 16, 22, 225]);
            stroke_round_rect(&mut pm, 1.0, 1.0, w as f32 - 2.0, rh as f32 - 2.0, 8.0, 1.2, [44, 50, 66, 255]);
        }
        let hk = cfg.hotkey("map_detect_now").unwrap_or("Ctrl+F8");
        let hint = if cfg.ui_lang.is_en() {
            format!("Select a map or press {hk}")
        } else {
            format!("Выберите карту в списке или {hk}")
        };
        draw_text(
            &mut pm,
            &fb.ui_bold,
            &hint,
            12.0,
            rh as f32 * 0.45,
            w as f32 - 24.0,
            13.0 * scale,
            [210, 216, 230, 255],
            TextAlign::Center,
            false,
        );
    }

    if title_h > 0 {
        let bar_y = rh as f32 + 2.0;
        let bar_h = (title_h as f32 - 3.0).max(18.0);
        if cfg.ui_theme.is_glass() {
            crate::overlay::glass_plate(&mut pm, 0.0, bar_y, w as f32, bar_h, 8.0);
        } else {
            fill_round_rect(&mut pm, 0.0, bar_y, w as f32, bar_h, 6.0, [14, 16, 22, 238]);
            stroke_round_rect(&mut pm, 0.5, bar_y, w as f32 - 1.0, bar_h, 6.0, 1.0, [44, 50, 66, 255]);
        }
        let title = if let Some(img) = loaded {
            if cfg.map_rotation != 0 {
                format!("{}  •  {}  •  {}°", img.title, img.creator, cfg.map_rotation)
            } else {
                format!("{}  •  {}", img.title, img.creator)
            }
        } else {
            cfg.ui_lang.t("ОВЕРЛЕЙ КАРТЫ", "MAP OVERLAY").into()
        };
        draw_text(
            &mut pm,
            &fb.ui_bold,
            &title,
            6.0,
            bar_y + 4.0 * scale,
            w as f32 - 12.0,
            12.5 * scale,
            [236, 240, 248, 255],
            TextAlign::Center,
            false,
        );
    }

    if cfg.edit_mode {
        stroke_round_rect(&mut pm, 1.0, 1.0, w as f32 - 2.0, h as f32 - 2.0, 6.0, 2.0, [245, 158, 11, 255]);
    }

    let (vx, vy, vw, vh) = crate::capture::virtual_screen_bounds();
    let right = gx + (sw - w as i32).max(0);
    let bottom = gy + (sh - h as i32).max(0);
    let (ox, oy) = match cfg.map_corner_preset {
        1 => (gx, gy),
        2 => (right, gy),
        3 => (gx, bottom),
        4 => (right, bottom),
        _ if cfg.map.x == -1 && cfg.map.y == -1 => (gx, gy),
        _ => (
            cfg.map.x.clamp(vx, (vx + vw - w as i32).max(vx)),
            cfg.map.y.clamp(vy, (vy + vh - h as i32).max(vy)),
        ),
    };

    (pm, ox, oy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrupted_map_names_use_the_embedded_aliases() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("assets/data");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("map_names.json"), b"{!broken").unwrap();
        let catalog = MapCatalog::load(root.path());
        assert_eq!(catalog.match_ocr_name(&["Hartshorne Mall".into()]), Some("Hartshorne Mall"));
    }

    #[test]
    fn recognizes_hartshorne_mall_when_no_scheme_is_available() {
        let mut catalog = MapCatalog::load(Path::new("."));
        catalog.entries.retain(|entry| entry.name_en != "Hartshorne Mall");
        for lines in [
            vec!["Hartshorne Mall".into(), "The Subdivisions".into()],
            vec!["HARTSHORNE".into(), "MALL".into()],
            vec!["ТОРГОВЫЙ ЦЕНТР".into(), "ХАРТШОРН".into()],
        ] {
            assert!(catalog.match_ocr_filtered(&lines, "Hens333", &[]).is_none());
            assert_eq!(catalog.match_ocr_name(&lines), Some("Hartshorne Mall"));
        }
        assert_eq!(catalog.unschematized_maps_matching("хартшорн").len(), 1);
        assert_eq!(catalog.match_ocr_name(&["The Subdivisions".into()]), None);
    }

    #[test]
    fn reported_intro_uses_runtime_capture_geometry_at_common_resolutions() {
        let fixture = image::load_from_memory(include_bytes!("../tests/fixtures/map-ocr/midwich-reported-title.png"))
            .unwrap().into_rgba8();
        let mut original = image::RgbaImage::from_pixel(1920, 1080, image::Rgba([32, 32, 32, 255]));
        image::imageops::replace(&mut original, &fixture, 0, 798);
        let catalog = MapCatalog::load(Path::new("."));
        let ocr = crate::vision::WinOcr::new();
        for (w, h) in [(1280, 720), (1920, 1080), (2560, 1440), (3840, 2160), (1920, 1200), (3440, 1440)] {
            let mut viewport = image::RgbaImage::from_pixel(w, h, image::Rgba([0, 0, 0, 255]));
            let game_w = w.min(h * 16 / 9);
            let game_h = h.min(w * 9 / 16);
            let resized = image::imageops::resize(&original, game_w, game_h, image::imageops::FilterType::Triangle);
            image::imageops::replace(&mut viewport, &resized, i64::from((w - game_w) / 2), i64::from((h - game_h) / 2));
            let mut bgra = viewport.into_raw();
            for pixel in bgra.chunks_exact_mut(4) { pixel.swap(0, 2); }
            let frame = Frame::from_bgra(w, h, bgra).into_game_view();
            let (x, y, cw, ch) = map_intro_region(frame.width as i32, frame.height as i32);
            let roi = frame.crop(x, y, cw, ch);
            assert!(may_contain_intro_title(&roi), "fast probe missed the title at {w}×{h}");
            let primary = ocr.recognize_frame_with_mode(&roi, 2);
            let entry = catalog.match_ocr_filtered(&primary, "Hens333", &[]).or_else(|| {
                let fallback = ocr.recognize_frame_with_mode(&dim_map_intro_frame(&roi), 2);
                catalog.match_ocr_filtered(&fallback, "Hens333", &[])
                    .or_else(|| catalog.match_intro_realm(&fallback, "Hens333", &[]))
            });
            assert_eq!(entry.map(|e| e.name_en.as_str()), Some("Midwich Elementary School"), "{w}×{h}: {primary:?}");
        }
        assert!(!may_contain_intro_title(&Frame::from_bgra(640, 200, vec![0; 640 * 200 * 4])));
    }

    #[test]
    fn every_catalog_map_can_be_identified_by_its_localized_name_and_realm() {
        let catalog = MapCatalog::load(Path::new("."));
        assert!(catalog.translations.len() >= 46);
        for map in &catalog.translations {
            for name in &map.all_names {
                for realm in &map.realm_names {
                    let footer = format!("{realm} - {name}");
                    assert_eq!(catalog.match_tab_map_name(&[footer.clone()]), Some(map.key.as_str()), "{footer}");
                }
            }
        }
    }

    #[test]
    fn distinct_realm_fallback_and_localized_tab_titles_use_catalog_data() {
        let catalog = MapCatalog::load(Path::new("."));
        for (title, expected) in [
            ("SILENT HILL — ESCUELA DE PRIMARIA MIDWICH", "Midwich Elementary School"),
            ("SILENT HILL — ÉCOLE PRIMAIRE MIDWICH", "Midwich Elementary School"),
            ("САЙЛЕНТ ХИЛЛ — НАЧАЛЬНАЯ ШКОЛА МИДВИЧА", "Midwich Elementary School"),
        ] {
            assert_eq!(catalog.match_tab_map_name(&[title.into()]), Some(expected));
        }
        assert!(catalog.match_intro_realm(&["AUTOHAVEN WRECKERS".into()], "Hens333", &[]).is_none());
        assert_eq!(catalog.match_intro_realm(&["SILENT HILL".into()], "Hens333", &[])
            .map(|entry| entry.name_en.as_str()), Some("Midwich Elementary School"));
    }

    #[test]
    fn midwich_tab_accepts_a_wrapped_or_partially_read_title() {
        let catalog = MapCatalog::load(Path::new("."));
        let allowed = ["Hens333".into()];
        for lines in [
            vec!["SILENT HILL", "MIDWICH ELEMENTARY SCHOOL", "A_Escape_02"],
            vec!["САЙЛЕНТ ХИЛЛ — НАЧАЛЬНАЯ", "ШКОЛА МИДВИЧА"],
            vec!["SILENT HILL — MIDWICH ELEMFNTARY SCH00L", "A_Escape_02"],
            vec!["САЙЛЕНТ ХИЛЛ — НАЧАЛЬНАЯ ШК0ЛА МИДВИЧА"],
            vec!["SILENT HILL — MIDWICH ELEMENTARY"],
        ] {
            let lines: Vec<_> = lines.into_iter().map(str::to_owned).collect();
            assert_eq!(
                catalog.match_tab_map(&lines, "Hens333", &allowed).map(|entry| entry.name_en.as_str()),
                Some("Midwich Elementary School"),
                "{lines:?}",
            );
            assert_eq!(catalog.match_tab_map_name(&lines), Some("Midwich Elementary School"));
        }
        for lines in [
            vec!["SILENT HILL", "A_Escape_02"],
            vec!["RACCOON CITY — MIDWICH ELEMENTARY SCHOOL"],
            vec!["SILENT HILL — THE GAME"],
            vec!["SILENT HILL — MIDWICH", "GIDEON MEAT PLANT — THE GAME"],
        ] {
            let lines: Vec<_> = lines.into_iter().map(str::to_owned).collect();
            assert!(catalog.match_tab_map(&lines, "Hens333", &allowed).is_none(), "{lines:?}");
            assert!(catalog.match_tab_map_name(&lines).is_none(), "{lines:?}");
        }
    }

    #[test]
    fn midwich_ocr_from_reported_intro_and_tab() {
        use crate::capture::Frame;
        use crate::vision::WinOcr;
        let catalog = MapCatalog::load(Path::new("."));
        let ocr = WinOcr::new();
        let load = |bytes| {
            let image = image::load_from_memory(bytes).unwrap().into_rgba8();
            let (w, h) = image.dimensions();
            let mut bgra = image.into_raw();
            for px in bgra.chunks_exact_mut(4) { px.swap(0, 2); }
            Frame::from_bgra(w, h, bgra)
        };
        let intro_frame = load(include_bytes!("../tests/fixtures/map-ocr/midwich-intro.png"));
        let intro = ocr.recognize_frame_with_mode(&intro_frame, 2);
        let fallback = ocr.recognize_frame_with_mode(&dim_map_intro_frame(&intro_frame), 1);
        let allowed = ["Hens333".into()];
        let intro_map = catalog.match_ocr_filtered(&intro, "Hens333", &allowed)
            .or_else(|| catalog.match_ocr_filtered(&fallback, "Hens333", &allowed))
            .or_else(|| catalog.match_intro_realm(&fallback, "Hens333", &allowed));
        assert_eq!(intro_map.map(|e| e.name_en.as_str()), Some("Midwich Elementary School"), "Intro OCR: {intro:?}, fallback OCR: {fallback:?}");
        let detected = intro_map.unwrap();

        let fixture = image::load_from_memory(include_bytes!("../tests/fixtures/map-ocr/midwich-tab.png")).unwrap().into_rgba8();
        let mut screen = image::RgbaImage::from_pixel(1920, 1080, image::Rgba([21, 23, 25, 255]));
        image::imageops::replace(&mut screen, &fixture, 740, 863);
        let mut bgra = screen.into_raw();
        for pixel in bgra.chunks_exact_mut(4) { pixel.swap(0, 2); }
        let footer = tab_map_footer_frame(&Frame::from_bgra(1920, 1080, bgra));
        let tab = ocr.recognize_frame(&footer);
        let enhanced = ocr.recognize_frame_with_mode(&boost_map_text(&footer), 1);
        let tab_map = catalog.match_tab_map(&tab, "Hens333", &allowed)
            .or_else(|| catalog.match_tab_map(&enhanced, "Hens333", &allowed));
        assert!(tab_map.is_some_and(|entry| detected.same_map(entry)), "Tab OCR: {tab:?}, enhanced OCR: {enhanced:?}");

        let russian = ["САЙЛЕНТ ХИЛЛ НАЧАЛЬНАЯ ШКОЛА МИДВИЧА".into(), "A_Escape_02".into()];
        assert!(detected.same_map(catalog.match_tab_map(&russian, "Hens333", &allowed).unwrap()));
        for lines in [
            &["САЙЛЕНТ ХИЛЛ".into()][..],
            &["САЙЛЕНТХИЛЛ".into()][..],
        ] {
            assert!(detected.same_map(catalog.match_intro_realm(lines, "Hens333", &allowed).unwrap()));
        }
        assert!(catalog.match_intro_realm(&["SILENT".into()], "Hens333", &allowed).is_none());
    }

    #[test]
    fn tab_footer_matches_the_realm_and_map_before_choosing_a_scheme() {
        let mut catalog = MapCatalog::load(Path::new("."));
        catalog.apply_images_index_json(EMBEDDED_IMAGES_INDEX);
        let select = |lines: &[&str], preferred: &str, allowed: &[String]| {
            let lines: Vec<_> = lines.iter().map(ToString::to_string).collect();
            catalog.match_tab_map(&lines, preferred, allowed)
        };
        let screenshot = ["DVARKA DEEPWOOD - NOSTROMO WRECKAGE", "213"];
        let hens = select(&screenshot, "Hens333", &[]).unwrap();
        let kaiser = select(&screenshot, "KaiserAleex", &[]).unwrap();
        assert_ne!(hens.file_path, kaiser.file_path);
        assert!(hens.same_map(kaiser));
        assert_eq!(select(&screenshot, "KaiserAleex", &["Hens333".into()]).unwrap().creator, "Hens333");
        assert!(select(&["RACCOON CITY - NOSTROMO WRECKAGE"], "Hens333", &[]).is_none());
        assert!(select(&["NOSTROMO WRECKAGE", "213"], "Hens333", &[]).is_none());
        assert!(select(&["DVARKA DEEPWOOD - NOSTROMO WRECKAGE", "DVARKA DEEPWOOD - TOBA LANDING"], "Hens333", &[]).is_none());
        let floor = select(&["МЯСОКОМБИНАТ «ГИДЕОН»—ИГРА"], "KaiserAleex", &[]).unwrap();
        assert_eq!(floor.creator, "KaiserAleex");
        assert!(floor.same_map(select(&["GIDEON MEAT PLANT - THE GAME"], "Hens333", &[]).unwrap()));
        let east = select(&["RACCOON CITY - RACCOON CITY POLICE STATION EAST WING"], "Hens333", &[]).unwrap();
        let west = select(&["RACCOON CITY - RACCOON CITY POLICE STATION WEST WING"], "Hens333", &[]).unwrap();
        assert!(!east.same_map(west));
    }

    #[test]
    fn tab_footer_handles_variations_diacritics_typos_and_low_ui_scale() {
        let catalog = MapCatalog::load(Path::new("."));
        for (line, expected) in [
            ("THE MACMILLAN ESTATE — COAL TOWER II", "Coal Tower"),
            ("ПОМЕСТЬЕ МАКМИЛЛАН — УГОЛЬНАЯ БАШНЯ II", "Coal Tower"),
            ("SPRINGWOOD — BADHAM PRESCHOOL IV", "Badham Preschool"),
            ("СПРИНГВУД — ДЕТСКИЙ САД БЭДХЕМ III", "Badham Preschool"),
            ("ОРМОНД — КУРОРТ «ГОРА ОРМОНД» II", "Mount Ormond Resort"),
            ("LERY'S MEMORIAL INSTITUTE — TREATMENT THEATRE", "Treatment Theatre"),
            ("AUT0HAVEN WRECKERS — WRECKERS YARD", "Wreckers' Yard"),
            ("ПОМЕСТЬЕ МАКМИЛАН — УГОЛЬНАЯ БАШНR", "Coal Tower"),
            ("I THE MACMILLAN ESTATE — COAL TOWER", "Coal Tower"),
            ("RACCOON CITY — RACCOON CITY P0LICE STATION EAST WING", "Raccoon City Police Station East Wing"),
            ("RACCOON CITY — RACCOON CITY P0LICE STATION WEST WING", "Raccoon City Police Station West Wing"),
        ] {
            let lines = [line.to_string()];
            assert_eq!(
                catalog.match_tab_map_name(&lines),
                Some(expected),
                "match_tab_map_name failed on: {line}"
            );
            assert!(
                catalog.match_tab_map(&lines, "Hens333", &[]).is_some(),
                "match_tab_map failed on: {line}"
            );
        }
        // Verify widened Tab footer crop covers 70% UI scale (y ≈ 71%) through 105% UI scale (y ≈ 92%).
        let screen = Frame::from_bgra(1920, 1080, vec![0; 1920 * 1080 * 4]);
        let footer = tab_map_footer_frame(&screen);
        assert!(footer.origin_y <= 760, "must cover 70% UI scale footer y≈766: got {}", footer.origin_y);
        assert!(footer.origin_y + footer.height as i32 >= 990, "must cover 105% UI scale footer");
    }

    #[test]
    #[ignore = "requires network and an isolated APPDATA profile"]
    fn live_catalog_download_and_offline_map_reopen() {
        assert_eq!(std::env::var("DBD_OVERLAY_NETWORK_TEST").as_deref(), Ok("1"), "set DBD_OVERLAY_NETWORK_TEST=1 and use an isolated APPDATA");
        let json = MapCatalog::fetch_remote_index_json().unwrap();
        let mut catalog = MapCatalog::load(Path::new("."));
        catalog.apply_images_index_json(&json);
        let entry = catalog.entries.iter().find(|e| e.creator == "Hens333" && e.name_en == "Coal Tower").unwrap();
        let local = MapCatalog::cache_path_for(&entry.file_path);
        let (img, checksum) = MapCatalog::download_or_cached_map(entry).unwrap();
        assert!(img.frame(0).width() > 100 && img.frame(0).height() > 100);
        assert_eq!(checksum, entry.md5);
        let (cached, _) = load_cached_image(&local, entry.md5.as_deref(), || panic!("unexpected HTTP request")).unwrap();
        assert_eq!(img.frame(0), cached.frame(0));
        println!("Live catalog: {} maps, downloaded {} ({}x{})", catalog.entries.len(), entry.file_path, img.frame(0).width(), img.frame(0).height());
    }

    #[test]
    fn switching_creator_preserves_floor_and_rejects_unrelated_maps() {
        let mut cat = MapCatalog::load(Path::new("."));
        let mut entries = Vec::new();
        for (creator, map) in [("A", "Test - Upper"), ("B", "Test - Lower"), ("B", "Test - Upper"), ("C", "Other")] {
            let mut entry = cat.entries[0].clone();
            entry.creator = creator.into();
            entry.name_en = map.into();
            entry.name_ru.clear();
            entry.file_path = format!("{creator}/{map}");
            entries.push(entry);
        }
        cat.entries = entries;
        assert_eq!(cat.find_same_map_for_creator("A/Test - Upper", "B").unwrap().name_en, "Test - Upper");
        assert!(cat.find_same_map_for_creator("A/Test - Upper", "C").is_none());
    }

    #[test]
    fn cache_recovers_corrupt_images_and_reuses_valid_files_offline() {
        let dir = tempfile::tempdir().unwrap();
        let local = dir.path().join("map.png");
        let mut bytes = std::io::Cursor::new(Vec::new());
        let img = image::DynamicImage::new_rgba8(32, 32);
        img.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        let valid = bytes.into_inner();
        let mut broken = valid[..33].to_vec();
        broken.resize(300, 0);
        assert!(load_cached_image(&local, None, || Ok(broken.clone())).is_err());
        assert!(!local.exists());
        std::fs::write(&local, &broken).unwrap();
        assert_eq!(load_cached_image(&local, None, || Ok(valid.clone())).unwrap().0.frame(0).width(), 32);
        assert_eq!(std::fs::read(&local).unwrap(), valid);
        assert_eq!(load_cached_image(&local, None, || panic!("unnecessary download")).unwrap().0.frame(0).height(), 32);
    }

    #[test]
    fn changed_map_checksum_refreshes_the_same_path_and_keeps_offline_fallback() {
        assert_eq!(image_md5(b"abc").as_deref(), Some("900150983cd24fb0d6963f7d28e17f72"));
        let dir = tempfile::tempdir().unwrap();
        let local = dir.path().join("map.png");
        let encode = |size| {
            let mut out = std::io::Cursor::new(Vec::new());
            image::DynamicImage::new_rgba8(size, size).write_to(&mut out, image::ImageFormat::Png).unwrap();
            out.into_inner()
        };
        let old = encode(20);
        let new = encode(32);
        let old_hash = image_md5(&old).unwrap();
        let new_hash = image_md5(&new).unwrap();
        let json = format!(r#"[{{"filePath":"maps/Hens333/Realm/Some Map.png","md5":"{new_hash}"}}]"#);
        let mut catalog = MapCatalog::load(Path::new("."));
        catalog.apply_images_index_json(&json);
        let expected = catalog.entries[0].md5.as_deref();
        assert_eq!(expected, Some(new_hash.as_str()));
        std::fs::write(&local, &old).unwrap();

        let (offline, revision) = load_cached_image(&local, expected, || Err("offline".into())).unwrap();
        assert_eq!(offline.frame(0).width(), 20);
        assert_eq!(revision.as_deref(), Some(old_hash.as_str()));
        load_cached_image(&local, expected, || Ok(encode(24))).unwrap();
        assert_eq!(std::fs::read(&local).unwrap(), old, "a mismatched response cannot replace the cache");

        let (current, revision) = load_cached_image(&local, expected, || Ok(new.clone())).unwrap();
        assert_eq!((current.frame(0).width(), revision.as_deref()), (32, Some(new_hash.as_str())));
        assert_eq!(std::fs::read(&local).unwrap(), new);
        assert_eq!(load_cached_image(&local, expected, || panic!("already current")).unwrap().0.frame(0).width(), 32);
    }

    #[test]
    fn catalog_loads_embedded_luca_entries_and_decodes_webp() {
        let cat = MapCatalog::load(Path::new("nonexistent_dir"));
        assert!(cat.entries.len() >= 200, "expected >=200 entries, got {}", cat.entries.len());
        assert!(cat.creators.contains(&"Hens333".to_string()));
        assert!(cat.creators.contains(&"KaiserAleex".to_string()));
        let webp = Path::new("target/test_coal.webp");
        if webp.is_file() {
            let img = image::open(webp).expect("should decode LucaFontanot Coal Tower.webp");
            assert!(img.width() > 100 && img.height() > 100);
        }
    }

    #[test]
    fn hens_midwich_plays_six_gif_frames_from_download_and_offline_cache() {
        let bytes = include_bytes!("../tests/fixtures/map-ocr/hens-midwich.webp");
        let catalog = MapCatalog::load(Path::new("."));
        let entry = catalog.match_tab_map(
            &["SILENT HILL - MIDWICH ELEMENTARY SCHOOL".into()], "Hens333", &[],
        ).unwrap();
        assert_eq!(entry.creator, "Hens333");
        let kaiser = catalog.match_tab_map(
            &["SILENT HILL - MIDWICH ELEMENTARY SCHOOL".into()], "KaiserAleex", &[],
        ).unwrap();
        assert!(entry.same_map(kaiser));
        assert_eq!(catalog.find_same_map_for_creator(&kaiser.file_path, "Hens333").unwrap().file_path, entry.file_path);
        assert_eq!(entry.md5, image_md5(bytes));
        assert_eq!(image::guess_format(bytes).unwrap(), ImageFormat::Gif);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("midwich.webp");
        let hash = entry.md5.as_deref();
        let (online, _) = load_cached_image(&path, hash, || Ok(bytes.to_vec())).unwrap();
        let (offline, _) = load_cached_image(&path, hash, || panic!("offline cache should be enough")).unwrap();
        assert_eq!(online.frames.len(), 6);
        assert_ne!(online.frame(0), online.frame(1));
        assert_eq!(&*online.frames, &*offline.frames);
        assert_eq!(offline.playback_at(0).0, 0);
        assert_eq!(offline.playback_at(offline.frames[0].0).0, 1);
        assert_eq!(offline.playback_at(offline.frames[5].0).0, 0);
        let map = LoadedMapImage {
            file_path: entry.file_path.clone(), md5: entry.md5.clone(), creator: entry.creator.clone(),
            title: entry.overlay_title(), picture: offline,
        };
        let cfg = Config::default();
        let (a, x1, y1) = render_map_overlay(&cfg, Some(&map), None, 0);
        let (b, x2, y2) = render_map_overlay(&cfg, Some(&map), None, 1);
        assert_eq!((x1, y1, a.width(), a.height()), (x2, y2, b.width(), b.height()));
        assert_ne!(a.data(), b.data());
    }

    #[test]
    fn animated_webp_and_apng_publish_frames_while_static_maps_do_not_tick() {
        // Decoder fixtures from image-rs/image-webp (reset_animation.webp)
        // and image-rs/image (tests/images/png/apng/ball.png).
        for bytes in [
            include_bytes!("../tests/fixtures/map-ocr/animated-sample.webp").as_slice(),
            include_bytes!("../tests/fixtures/map-ocr/animated-sample.png").as_slice(),
        ] {
            let picture = decode_map(bytes).unwrap();
            assert!(picture.frames.len() >= 2);
            assert_eq!(picture.playback_at(picture.frames[0].0).0, 1);
        }
        let picture = MapPicture::from(RgbaImage::new(8, 8));
        assert_eq!(picture.playback_at(100_000), (0, None));
    }

    #[test]
    #[ignore = "requires a snapshot of the upstream index and map files"]
    fn audit_upstream_map_pack() {
        let folder = PathBuf::from(std::env::var_os("DBD_MAP_AUDIT_DIR").expect("path to map snapshot"));
        let index = std::fs::read_to_string(folder.join("images.json")).unwrap();
        let mut catalog = MapCatalog::load(Path::new("."));
        catalog.apply_images_index_json(&index);
        assert_eq!(catalog.entries.len(), serde_json::from_str::<Vec<ImagesIndexItem>>(&index).unwrap().len());
        let mut animated = Vec::new();
        let mut problems = Vec::new();
        for entry in &catalog.entries {
            let local = MapCatalog::cache_path_for(&entry.file_path);
            let bytes = std::fs::read(folder.join(local.file_name().unwrap())).unwrap();
            assert_eq!(entry.md5, image_md5(&bytes), "{}", entry.file_path);
            match decode_map(&bytes) {
                Ok(picture) if picture.frames.len() > 1 => animated.push((&entry.file_path, picture.frames.len())),
                Ok(_) => {}
                Err(error) => problems.push(format!("{}: {error}", entry.file_path)),
            }
        }
        println!("{} maps across {} creators, animated: {animated:?}", catalog.entries.len(), catalog.creators.len());
        assert!(problems.is_empty(), "{problems:#?}");
    }

    #[test]
    fn hens_callouts_html_parser_merges_new_maps_dark_pack_and_deduplicates() {
        let html = r#"
<section class="realm" id="macmillan-estate"><h2 class="realm-name"><span class="tick"></span>MacMillan Estate<span class="realm-count">5<span data-variation>+5 old</span></span></h2><ul>
<li data-map="coal tower"><a href="/callouts/coal-tower"><img src="/_astro/coal-tower.B6Izm6ck_ZsA0VD.webp" data-style="classic"><img src="/_astro/coal-tower.DARK1234_abcde.webp" data-style="dark"><span class="map-name">Coal Tower</span></a></li>
<li data-map="coal tower ii" data-variation><a href="/callouts/coal-tower-ii"><img src="/_astro/coal-tower-ii.B6Izm6ck_ZsA0VD.webp" data-style="classic"><span class="map-name">Coal Tower II</span></a></li>
</ul></section>
<section class="realm" id="raccoon-city"><h2 class="realm-name"><span class="tick"></span>Raccoon City<span class="realm-count">2</span></h2><ul>
<li data-map="rpd east wing"><a href="/callouts/rpd-east-wing"><img src="/_astro/rpd-east-wing.CI_1Bknc_bbbkA.webp" data-style="classic"><img src="/_astro/rpd-east-wing.DARK5678_xyz.webp" data-style="dark"><span class="map-name">RPD East Wing</span></a></li>
</ul></section>
<section class="realm" id="the-subdivisions"><h2 class="realm-name"><span class="tick"></span>The Subdivisions<span class="realm-count">1</span></h2><ul>
<li data-map="hartshorne mall"><a href="/callouts/hartshorne-mall"><img src="/_astro/hartshorne-mall.CfVBgDQ1_Lym27.webp" data-style="classic"><img src="/_astro/hartshorne-mall.CfVBgDQ1_Lym27.webp" data-style="dark"><span class="map-name">Hartshorne Mall</span></a></li>
</ul></section>
<section class="realm" id="new-realm"><h2 class="realm-name"><span class="tick"></span>Neon &#39;84<span class="realm-count">1</span></h2><ul>
<li data-map="future lab"><a href="/callouts/future-lab"><img src="/_astro/future-lab.AaBbCcDd_EfGhI.webp" data-style="classic"><span class="map-name">Future Lab</span></a></li>
</ul></section>"#;
        let parsed = parse_hens_callouts_html(html);
        assert_eq!(parsed.len(), 4, "data-variation Coal Tower II must be skipped: {parsed:?}");
        assert_eq!(parsed[0].realm, "MacMillan Estate");
        assert_eq!(parsed[0].name, "Coal Tower");
        assert!(parsed[0].dark_url.is_some());
        assert_eq!(parsed[2].realm, "The Subdivisions");
        assert_eq!(parsed[2].name, "Hartshorne Mall");
        assert!(parsed[2].dark_url.is_none(), "identical classic/dark URL should collapse to None");
        assert_eq!(parsed[3].realm, "Neon '84");
        assert_eq!(parsed[3].name, "Future Lab");

        // Verify loaded default catalog has Hartshorne Mall in Hens333 without duplicating existing Luca maps,
        // exposes Hens333 (Dark), and auto-detects Hartshorne Mall in both EN and RU!
        let mut catalog = MapCatalog::load(Path::new("."));
        assert_eq!(catalog.creators[0], "Hens333");
        assert_eq!(catalog.creators[1], "Hens333 (Dark)");
        let hens_count = catalog.count_for_creator("Hens333");
        assert_eq!(hens_count, 46, "Hens333 should have 45 Luca maps + 1 Hartshorne Mall with zero duplicates");
        let dark_count = catalog.count_for_creator("Hens333 (Dark)");
        assert!(dark_count >= 44, "Hens333 (Dark) should expose full Hens map set, got {dark_count}");

        for lines in [
            vec!["HARTSHORNE MALL".into()],
            vec!["ТОРГОВЫЙ ЦЕНТР ХАРТШОРН".into()],
        ] {
            let m = catalog.match_ocr(&lines, "Hens333").expect("Hartshorne Mall OCR match");
            assert_eq!(m.creator, "Hens333");
            assert_eq!(m.name_en, "Hartshorne Mall");
            assert!(m.source_url.as_deref().is_some_and(|u| u.starts_with("https://hens333.com/_astro/hartshorne-mall.")));
        }
        for tab_lines in [
            vec!["THE SUBDIVISIONS - HARTSHORNE MALL".into()],
            vec!["ПОДОТДЕЛЫ - ТОРГОВЫЙ ЦЕНТР ХАРТШОРН".into()],
        ] {
            let m = catalog.match_tab_map(&tab_lines, "Hens333", &[]).expect("Hartshorne Mall Tab match");
            assert_eq!(m.creator, "Hens333");
            assert_eq!(m.name_en, "Hartshorne Mall");
        }

        // Future map not yet in map_names.json still works immediately via EN OCR & Tab when fetched from hens333.com!
        catalog.apply_hens_callouts(&parsed);
        assert_eq!(catalog.entries.iter().filter(|e| e.creator == "Hens333" && e.name_en == "Coal Tower").count(), 1);
        assert_eq!(catalog.entries.iter().filter(|e| e.creator == "Hens333" && e.name_en.contains("East Wing")).count(), 1);
        let future = catalog.match_ocr(&["FUTURE LAB".into()], "Hens333").expect("brand-new future map matches");
        assert_eq!(future.creator, "Hens333");
        assert_eq!(future.name_en, "Future Lab");
        let future_tab = catalog.match_tab_map(&["NEON '84 - FUTURE LAB".into()], "Hens333", &[])
            .expect("brand-new future map Tab matches");
        assert_eq!(future_tab.name_en, "Future Lab");
    }

    #[test]
    fn hens_full_res_url_and_url_cache_invalidation_with_offline_fallback() {
        assert_eq!(
            hens_full_res_url("https://hens333.com/_astro/hartshorne-mall.CfVBgDQ1_Lym27.webp").as_deref(),
            Some("https://hens333.com/_astro/hartshorne-mall.CfVBgDQ1.webp")
        );
        assert_eq!(
            hens_full_res_url("https://hens333.com/_astro/the-pale-rose.DI_f5s_n_Z1Lrhug.webp").as_deref(),
            Some("https://hens333.com/_astro/the-pale-rose.DI_f5s_n.webp")
        );
        assert_eq!(
            hens_full_res_url("https://hens333.com/_astro/fallen-refuge.C3z_V0OH_ktQyD.webp").as_deref(),
            Some("https://hens333.com/_astro/fallen-refuge.C3z_V0OH.webp")
        );
        assert_eq!(hens_full_res_url("https://hens333.com/_astro/hartshorne-mall.CfVBgDQ1.webp"), None);

        let dir = tempfile::tempdir().unwrap();
        let local = dir.path().join("hartshorne.png");
        let mut png_v1 = Vec::new();
        image::DynamicImage::ImageRgba8(RgbaImage::from_pixel(4, 4, image::Rgba([20, 40, 80, 255])))
            .write_to(&mut std::io::Cursor::new(&mut png_v1), ImageFormat::Png)
            .unwrap();
        let mut png_v2 = Vec::new();
        image::DynamicImage::ImageRgba8(RgbaImage::from_pixel(4, 4, image::Rgba([200, 120, 40, 255])))
            .write_to(&mut std::io::Cursor::new(&mut png_v2), ImageFormat::Png)
            .unwrap();

        let u1 = "https://hens333.com/_astro/hartshorne-mall.AAAAAAAA_11111.webp";
        let u2 = "https://hens333.com/_astro/hartshorne-mall.BBBBBBBB_22222.webp";

        let (pic1, rev1) = load_cached_url_image(&local, u1, || Ok(png_v1.clone())).unwrap();
        assert_eq!(rev1.as_deref(), Some(u1));
        assert_eq!(pic1.frame(0).get_pixel(0, 0).0, [20, 40, 80, 255]);

        // Same URL -> instant cache hit with zero network call
        let (cached, rev_c) = load_cached_url_image(&local, u1, || panic!("unexpected network fetch")).unwrap();
        assert_eq!(rev_c.as_deref(), Some(u1));
        assert_eq!(cached.frame(0).get_pixel(0, 0).0, [20, 40, 80, 255]);

        // Updated URL while offline -> falls back to stale v1 cache gracefully
        let (stale, rev_s) = load_cached_url_image(&local, u2, || Err("offline".into())).unwrap();
        assert_eq!(rev_s.as_deref(), Some(u1));
        assert_eq!(stale.frame(0).get_pixel(0, 0).0, [20, 40, 80, 255]);

        // Updated URL while online -> downloads v2 and updates sidecar
        let (fresh, rev_f) = load_cached_url_image(&local, u2, || Ok(png_v2.clone())).unwrap();
        assert_eq!(rev_f.as_deref(), Some(u2));
        assert_eq!(fresh.frame(0).get_pixel(0, 0).0, [200, 120, 40, 255]);
    }

    #[test]
    fn endgame_ocr_rejects_short_word_prose_but_accepts_real_key_hints() {
        assert!(!is_endgame_ocr(&["Are you ready".into()]));
        assert!(!is_endgame_ocr(&["You can continue".into()]));
        assert!(!is_endgame_ocr(&["Вы не готовы".into()]));
        assert!(is_endgame_ocr(&["Не готов".into()]));
        assert!(is_endgame_ocr(&["[ESC] CONTINUE".into()]));
        assert!(is_endgame_ocr(&["SPECTATE CONTINUE".into()]));
        assert!(is_endgame_ocr(&["НАБЛЮДАТЬ ПРОДОЛЖИТЬ".into()]));
        // Main Menu bottom-left `QUIT [ESC]` / `ВЫХОД [ESC]` confirms Lobby, while mid-match `BACK [ESC]` / bare `QUIT` do not!
        assert!(is_endgame_ocr(&["QUIT [ESC]".into()]));
        assert!(is_endgame_ocr(&["QUlT [Escl".into()]));
        assert!(is_endgame_ocr(&["ВЫХОД [ESC]".into()]));
        assert!(!is_endgame_ocr(&["BACK [ESC]".into()]));
        assert!(!is_endgame_ocr(&["QUIT".into()]));
    }

    #[test]
    fn split_tab_realm_and_title_handles_dropped_apostrophes_and_merged_realm_words() {
        // `fold("Léry's Memorial Institute")` splits `lery's` into two words ("lery s"), whereas
        // OCR frequently drops the apostrophe ("lerys memorial institute treatment theatre").
        let realm = fold("Léry's Memorial Institute");
        let ocr = fold("LERYS MEMORIAL INSTITUTE - TREATMENT THEATRE");
        let (title, dist) = split_tab_realm_and_title(&ocr, &realm)
            .expect("dropped apostrophe in realm must still split cleanly");
        assert_eq!(title, "treatment theatre");
        assert_eq!(dist, 0);

        // Merged realm words (e.g. OCR drops a space in "Coldwind Farm")
        let realm2 = fold("Coldwind Farm");
        let ocr2 = fold("COLDWINDFARM ROTTEN FIELDS");
        let (title2, dist2) = split_tab_realm_and_title(&ocr2, &realm2)
            .expect("merged realm words must still split cleanly");
        assert_eq!(title2, "rotten fields");
        assert_eq!(dist2, 0);
    }
}
