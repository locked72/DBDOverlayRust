use serde::Deserialize;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::config::Config;
use super::ocr::{
    compact, directions_compatible, fold, fold_map_name, fold_realm, levenshtein,
    levenshtein_bounded, strip_suffix, tab_map_lines, tab_map_title_pre, FoldedMapName,
    FoldedRealm,
};
use super::render::{decode_map, MapPicture};

pub const IMAGES_BASE: &str =
    "https://raw.githubusercontent.com/LucaFontanot/dbd-map-overlay/refs/heads/generated-pictures/";
pub const HENS_CALLOUTS_BASE: &str = "https://hens333.com";
pub const HENS_CALLOUTS_URL: &str = "https://hens333.com/callouts";

const EMBEDDED_MAP_NAMES: &str = include_str!("../../assets/data/map_names.json");
pub(super) const EMBEDDED_IMAGES_INDEX: &str = include_str!("../../assets/data/images.json");
const EMBEDDED_HENS_CALLOUTS: &str = include_str!("../../assets/data/hens_callouts.json");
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
    pub local_path: Option<PathBuf>, // Direct local filesystem path for user-imported custom callouts
    pub md5: Option<String>,
    pub creator: String,
    pub realm: String,
    pub name_en: String,
    pub name_ru: String,
    pub realm_ru: String,
    pub all_names: Vec<String>,
    folded_realms: Vec<FoldedRealm>,
    folded_names: Vec<FoldedMapName>,
    folded_scheme_name: String,
    folded_name_ru: String,
    is_gideon_realm: bool,
    is_floor_variant: bool,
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
pub(super) struct ImagesIndexItem {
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
pub(super) struct NameTranslation {
    pub(super) key: String,
    pub(super) realm: String,
    pub(super) ru: String,
    pub(super) realm_ru: String,
    pub(super) realm_names: Vec<String>,
    pub(super) all_names: Vec<String>,
    pub(super) folded_realms: Vec<FoldedRealm>,
    pub(super) folded_names: Vec<FoldedMapName>,
    pub(super) compact_realm_no_the: String,
    pub(super) compact_key_no_the: String,
}

#[derive(Clone)]
pub struct MapCatalog {
    pub entries: Vec<MapEntry>,
    pub creators: Vec<String>,
    pub cached_counts: HashMap<String, usize>,
    pub(super) translations: Vec<NameTranslation>,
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
                    let folded_realms = realm_names.iter().map(|r| fold_realm(r)).collect();
                    let folded_names = all_names.iter().map(|n| fold_map_name(n)).collect();
                    translations.push(NameTranslation {
                        key: m.key,
                        realm: realm.key.clone(),
                        ru,
                        realm_ru: realm_ru.clone(),
                        realm_names: realm_names.clone(),
                        all_names,
                        folded_realms,
                        folded_names,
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

            let folded_realms = realm_names.iter().map(|r| fold_realm(r)).collect();
            let folded_names = all_names.iter().map(|n| fold_map_name(n)).collect();
            let folded_scheme_name = fold(strip_suffix(&file_stem));
            let folded_name_ru = fold(&name_ru);
            let is_gideon_realm = realm.to_ascii_lowercase().contains("gideon");
            let is_floor_variant = file_stem.contains("Floor");
            entries.push(MapEntry {
                file_path: fp,
                source_url: None,
                local_path: None,
                md5: item.md5.filter(|hash| hash.len() == 32 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
                    .map(|hash| hash.to_ascii_lowercase()),
                creator,
                realm,
                name_en: file_stem,
                name_ru,
                realm_ru,
                all_names,
                folded_realms,
                folded_names,
                folded_scheme_name,
                folded_name_ru,
                is_gideon_realm,
                is_floor_variant,
            });
        }

        if entries.is_empty() {
            return;
        }
        for custom in self.entries.iter().filter(|e| e.local_path.is_some()) {
            if !creators.contains(&custom.creator) {
                creators.push(custom.creator.clone());
            }
            entries.push(custom.clone());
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
            let folded_realms = realm_names.iter().map(|r| fold_realm(r)).collect();
            let folded_names = all_names.iter().map(|n| fold_map_name(n)).collect();
            let folded_scheme_name = fold(strip_suffix(name));
            let folded_name_ru = fold(&name_ru);
            let is_gideon_realm = realm.to_ascii_lowercase().contains("gideon");
            let is_floor_variant = name.contains("Floor");
            MapEntry {
                file_path,
                source_url: Some(url.to_string()),
                local_path: None,
                md5: None,
                creator: creator.to_string(),
                realm: realm.to_string(),
                name_en: name.to_string(),
                name_ru,
                realm_ru,
                all_names,
                folded_realms,
                folded_names,
                folded_scheme_name,
                folded_name_ru,
                is_gideon_realm,
                is_floor_variant,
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

    /// Imports user-supplied callout images from a local directory (`<dir>/<Map>.png` or `<dir>/<Realm>/<Map>.png`)
    /// under creator `"Custom"`, matching built-in RU/EN map names so OCR auto-detect works on them too!
    pub fn load_custom_folder(&mut self, dir: &Path) -> Result<usize, String> {
        self.entries.retain(|e| e.local_path.is_none());
        let mut added = 0usize;
        let is_supported = |p: &Path| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif"))
        };
        if !dir.is_dir() {
            self.rebuild_creators_and_counts();
            return Err("Custom callouts folder does not exist".into());
        }
        let mut discovered: Vec<(String, PathBuf)> = Vec::new();
        let rd = std::fs::read_dir(dir).map_err(|e| format!("Failed to read folder: {e}"))?;
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_file() && is_supported(&path) {
                discovered.push(("Custom".to_string(), path));
            } else if path.is_dir() {
                let realm_name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Custom")
                    .to_string();
                if let Ok(sub) = std::fs::read_dir(&path) {
                    for sub_entry in sub.flatten() {
                        let sp = sub_entry.path();
                        if sp.is_file() && is_supported(&sp) {
                            discovered.push((realm_name.clone(), sp));
                        }
                    }
                }
            }
        }
        discovered.sort_by(|a, b| a.1.cmp(&b.1));
        for (folder_realm, path) in discovered {
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned) else {
                continue;
            };
            let ext = path
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("png")
                .to_ascii_lowercase();
            let tr = self.find_translation(&folder_realm, &stem);
            let realm = tr.map(|t| t.realm.clone()).unwrap_or(folder_realm);
            let name_ru = tr.map(|t| t.ru.clone()).unwrap_or_default();
            let realm_ru = tr.map(|t| t.realm_ru.clone()).unwrap_or_else(|| realm.clone());
            let mut realm_names = tr.map(|t| t.realm_names.clone()).unwrap_or_default();
            if !realm_names.iter().any(|r| r.eq_ignore_ascii_case(&realm)) {
                realm_names.push(realm.clone());
            }
            let mut all_names = tr.map(|t| t.all_names.clone()).unwrap_or_default();
            if !all_names.iter().any(|n| n.eq_ignore_ascii_case(&stem)) {
                all_names.push(stem.clone());
            }
            let file_path = format!(
                "custom/{}/{}.{}",
                sanitize_path_segment(&realm),
                sanitize_path_segment(&stem),
                ext
            );
            let folded_realms = realm_names.iter().map(|r| fold_realm(r)).collect();
            let folded_names = all_names.iter().map(|n| fold_map_name(n)).collect();
            let folded_scheme_name = fold(strip_suffix(&stem));
            let folded_name_ru = fold(&name_ru);
            let is_gideon_realm = realm.to_ascii_lowercase().contains("gideon");
            let is_floor_variant = stem.contains("Floor");
            self.entries.push(MapEntry {
                file_path,
                source_url: None,
                local_path: Some(path),
                md5: None,
                creator: "Custom".to_string(),
                realm,
                name_en: stem,
                name_ru,
                realm_ru,
                all_names,
                folded_realms,
                folded_names,
                folded_scheme_name,
                folded_name_ru,
                is_gideon_realm,
                is_floor_variant,
            });
            added += 1;
        }
        self.rebuild_creators_and_counts();
        Ok(added)
    }

    pub fn clear_custom_folder(&mut self) {
        self.entries.retain(|e| e.local_path.is_none());
        self.rebuild_creators_and_counts();
    }

    fn rebuild_creators_and_counts(&mut self) {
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
    }

    /// Scans the local offline map cache directory on disk (safe to run outside any RwLock!).
    pub fn scan_cached_map_files() -> std::collections::HashSet<String> {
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
        valid_files
    }

    /// Updates in-memory per-creator cached map counts from a pre-scanned set (~5 µs, zero disk I/O).
    pub fn apply_cached_map_files(&mut self, valid_files: &std::collections::HashSet<String>) {
        let mut counts = HashMap::new();
        for e in &self.entries {
            if e.local_path.is_some() {
                *counts.entry(e.creator.clone()).or_insert(0) += 1;
                continue;
            }
            if !valid_files.is_empty() {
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

    pub fn refresh_cached_counts(&mut self) {
        let valid_files = Self::scan_cached_map_files();
        self.apply_cached_map_files(&valid_files);
    }

    pub fn find_same_map_for_creator(&self, current_fp: &str, new_creator: &str) -> Option<&MapEntry> {
        let cur = self.by_file_path(current_fp)?;
        let target_key = compact(strip_suffix(&cur.name_en));
        self.entries.iter()
            .filter(|e| e.creator == new_creator)
            .filter(|e| compact(strip_suffix(&e.name_en)) == target_key
                || (!cur.name_ru.is_empty() && e.name_ru == cur.name_ru && e.realm_ru == cur.realm_ru))
            .min_by_key(|e| (
                e.name_en != cur.name_en,
                e.is_floor_variant != cur.is_floor_variant,
                levenshtein(&e.name_en, &cur.name_en),
            ))
    }

    fn find_translation(&self, realm: &str, file_stem: &str) -> Option<&NameTranslation> {
        let fr = compact(realm).replace("the", "");
        let raw_ff = compact(strip_suffix(file_stem)).replace("the", "");
        // Handle known creator filename quirks (e.g. swapped realm/map for Crotus Prenn, Raccoon City East/West)
        let ff = if raw_ff == "crotusprennasylum" && fr.contains("disturbedward") {
            "disturbedward".to_string()
        } else if raw_ff == "gideonmeatplant" && fr.contains("gideon") {
            "game".to_string()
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
            map.folded_names
                .iter()
                .any(|name| lines.contains(&name.folded) || joined.contains(&name.folded))
                .then_some(map.key.as_str())
        })
    }

    /// Resolves a clean bilingual map name (`EN` + optional `RU`) from a matched `MapEntry`
    /// for Pablo match history, normalizing 2-floor diagram variants (e.g. `"(Upper Floor)"`,
    /// `"The Game 1 (Upper Floor)"`) and creator aliases to canonical map names.
    pub fn match_map_name_from_entry(&self, entry: &MapEntry) -> Option<crate::memes::MatchMapName> {
        if let Some(t) = self.find_translation(&entry.realm, &entry.name_en) {
            return crate::memes::MatchMapName::new(t.key.clone(), Some(t.ru.clone()));
        }
        let en = strip_suffix(&entry.name_en).trim();
        let ru = if !entry.name_ru.trim().is_empty() {
            Some(entry.name_ru.trim().to_owned())
        } else {
            let folded = fold(en);
            self.translations
                .iter()
                .find(|t| fold(&t.key) == folded)
                .map(|t| t.ru.clone())
        };
        crate::memes::MatchMapName::new(en, ru)
    }

    /// Resolves a clean bilingual map name from a canonical map key, floor-variant label, or
    /// unavailable map title.
    pub fn match_map_name_from_key(&self, key: &str) -> Option<crate::memes::MatchMapName> {
        let clean = key.trim();
        if clean.is_empty() {
            return None;
        }
        let stripped = strip_suffix(clean).trim();
        let folded_clean = fold(clean);
        let folded_stripped = fold(stripped);
        if let Some(t) = self.translations.iter().find(|t| {
            t.key.eq_ignore_ascii_case(clean)
                || t.key.eq_ignore_ascii_case(stripped)
                || fold(&t.key) == folded_clean
                || fold(&t.key) == folded_stripped
                || t.all_names
                    .iter()
                    .any(|n| fold(n) == folded_clean || fold(n) == folded_stripped)
        }) {
            return crate::memes::MatchMapName::new(t.key.clone(), Some(t.ru.clone()));
        }
        if let Some(t) = self.find_translation("", clean) {
            return crate::memes::MatchMapName::new(t.key.clone(), Some(t.ru.clone()));
        }
        crate::memes::MatchMapName::new(if stripped.is_empty() { clean } else { stripped }, None)
    }

    /// Resolves a clean bilingual map name from an inbound SWF map payload without requiring
    /// callout diagrams or creator filters to match.
    pub fn match_map_name_from_swf(
        &self,
        name_en: &str,
        name_ru: &str,
        realm: &str,
        file_path: &str,
        unavailable_name: Option<&str>,
    ) -> Option<crate::memes::MatchMapName> {
        if !file_path.is_empty() {
            if let Some(entry) = self.by_file_path(file_path) {
                if let Some(name) = self.match_map_name_from_entry(entry) {
                    return Some(name);
                }
            }
        }
        if !name_en.trim().is_empty() {
            if let Some(t) = self.find_translation(realm, name_en) {
                return crate::memes::MatchMapName::new(t.key.clone(), Some(t.ru.clone()));
            }
            if let Some(name) = self.match_map_name_from_key(name_en) {
                if name.ru.is_some() || name_ru.trim().is_empty() {
                    return Some(name);
                }
                return crate::memes::MatchMapName::new(name.en, Some(name_ru.trim().to_owned()));
            }
        }
        if let Some(unavail) = unavailable_name {
            if let Some(name) = self.match_map_name_from_key(unavail) {
                return Some(name);
            }
        }
        crate::memes::MatchMapName::new(
            strip_suffix(name_en),
            (!name_ru.trim().is_empty()).then(|| name_ru.trim().to_owned()),
        )
    }

    pub fn unschematized_maps_matching(&self, query: &str) -> Vec<String> {
        let q_direct = fold(query);
        if q_direct.is_empty() {
            return Vec::new();
        }
        let q_en_ru = fold(&crate::ui::swap_en_to_ru(query));
        let q_ru_en = fold(&crate::ui::swap_ru_to_en(query));
        self.translations.iter().filter(|map| {
            map.all_names.iter().any(|name| {
                let folded = fold(name);
                folded.contains(&q_direct)
                    || (!q_en_ru.is_empty() && folded.contains(&q_en_ru))
                    || (!q_ru_en.is_empty() && folded.contains(&q_ru_en))
            })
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
        let is_gameplay_prompt = |l: &str| {
            l.contains("dead hard")
                || l.contains("throw tap")
                || l.contains("charge hold")
                || l.contains("open escape")
        };
        let folded: Vec<String> = lines
            .iter()
            .map(|l| fold(l))
            .filter(|f| f.chars().count() >= 3 && !is_gameplay_prompt(f))
            .collect();
        if folded.is_empty() {
            return None;
        }
        // Include adjacent 2-line wrapped pairs for fuzzy matching (e.g. 2-line intro banners with 1 typo).
        let mut fuzzy_lines: Vec<String> = folded.clone();
        for pair in folded.windows(2) {
            fuzzy_lines.push(format!("{} {}", pair[0], pair[1]));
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
            } - if e.is_floor_variant { 2 } else { 0 };
            // Gideon Meat Plant is a single-map realm ("The Game" / "Игра"), so recognizing the
            // distinctive realm banner ("МЯСОКОМБИНАТ ГИДЕОН" / "GIDEON MEAT PLANT") uniquely identifies it!
            if has_gideon_realm && e.is_gideon_realm {
                let sc = 115 + creator_bonus;
                if best.map(|b| sc > b.0).unwrap_or(true) {
                    best = Some((sc, e));
                }
            }
            for nf in &e.folded_names {
                if nf.nchars < 4 {
                    continue;
                }
                // Guard short/ambiguous map titles ("игра", "the game", "le jeu") against loading tips like
                // "играть", "выиграть", "during the game": require standalone exact line OR Gideon realm text!
                if nf.is_ambiguous_game {
                    let exact_line = folded.iter().any(|l| l == &nf.folded);
                    if !(exact_line || has_gideon_realm) {
                        continue;
                    }
                }
                let whole_phrase_hit = joined_padded.contains(&nf.padded)
                    || (nf.compact_chars >= 8 && joined_compact.contains(&nf.compact));
                if whole_phrase_hit {
                    let sc = 120 + (nf.nchars as i32 * 2) + creator_bonus;
                    if best.map(|b| sc > b.0).unwrap_or(true) {
                        best = Some((sc, e));
                    }
                } else if nf.nchars >= 6 {
                    // Only allow Levenshtein fuzzy match on non-trivial names (>= 6 chars) so "игру"/"игре" never match!
                    // Keep short titles (< 12 chars, e.g. "dead sands") at edit distance <= 1 so unrelated
                    // two-word gameplay prompts ("dead hards") cannot collide with a 2-letter substitution.
                    let max_d = if nf.nchars >= 16 {
                        3
                    } else if nf.nchars >= 12 {
                        2
                    } else {
                        1
                    };
                    for line in &fuzzy_lines {
                        let d = levenshtein_bounded(line, &nf.folded, max_d);
                        if d <= max_d && directions_compatible(line, &nf.folded) {
                            let sc = 85 - (d as i32 * 16) + (nf.nchars as i32) + creator_bonus;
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
                let dist = map.folded_realms.iter()
                    .filter_map(|realm| tab_map_title_pre(&line, realm, &map.folded_names).map(|(_, d)| d))
                    .min()?;
                Some((dist, map.key.as_str()))
            }).min_by_key(|(dist, _)| *dist);
            let Some((min_dist, key)) = best_for_line else { continue };
            // Reject ambiguous single-line ties between two different maps at the same edit distance.
            let tie = self.translations.iter().any(|map| {
                map.key.as_str() != key
                    && map.folded_realms.iter().any(|realm| {
                        tab_map_title_pre(&line, realm, &map.folded_names)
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
        let aliases: Vec<_> = tab_map_lines(lines)
            .iter()
            .map(|line| line.strip_prefix("the ").unwrap_or(line).replace(' ', ""))
            .collect();
        let mut maps = self.translations.iter().filter(|map| {
            map.folded_realms
                .iter()
                .any(|realm| aliases.contains(&realm.compact_no_the))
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
                let (title, dist) = entry.folded_realms.iter()
                    .filter_map(|realm| tab_map_title_pre(&line, realm, &entry.folded_names))
                    .min_by_key(|(_, d)| *d)?;
                Some((entry, title, dist))
            }).collect();
            let Some(&(entry, _, min_dist)) = candidates.iter().min_by_key(|(entry, title, dist)| {
                (
                    *dist,
                    entry.creator != preferred,
                    entry.creator != "Hens333",
                    entry.folded_scheme_name != *title && entry.folded_name_ru != *title,
                    entry.is_floor_variant,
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

    /// Resolves a map received from an SWF party member using THIS player's preferred creator
    /// and allowed-creator filter, so everyone sees the same map in their own favorite callout style!
    pub fn match_swf_map(
        &self,
        name_en: &str,
        name_ru: &str,
        realm: &str,
        file_path: &str,
        preferred_creator: &str,
        allowed_creators: &[String],
    ) -> Option<&MapEntry> {
        if !file_path.is_empty() {
            if let Some(entry) = self.find_same_map_for_creator(file_path, preferred_creator) {
                if allowed_creators.is_empty() || allowed_creators.iter().any(|c| c == &entry.creator) {
                    return Some(entry);
                }
            }
            if let Some(base) = self.by_file_path(file_path) {
                if allowed_creators.is_empty() || allowed_creators.iter().any(|c| c == &base.creator) {
                    return Some(base);
                }
            }
        }
        if !realm.is_empty() && !name_en.is_empty() {
            if let Some(entry) = self.match_tab_map(
                &[format!("{realm} - {name_en}")],
                preferred_creator,
                allowed_creators,
            ) {
                return Some(entry);
            }
        }
        let mut lines = Vec::new();
        if !name_en.is_empty() {
            lines.push(name_en.to_string());
        }
        if !name_ru.is_empty() && name_ru != name_en {
            lines.push(name_ru.to_string());
        }
        if !lines.is_empty() {
            if let Some(entry) = self.match_ocr_filtered(&lines, preferred_creator, allowed_creators) {
                return Some(entry);
            }
            // Fallback across all creators if the user's strict allowed list doesn't cover this map.
            if !allowed_creators.is_empty() {
                if let Some(entry) = self.match_ocr_filtered(&lines, preferred_creator, &[]) {
                    return Some(entry);
                }
            }
        }
        None
    }

    pub fn download_or_cached_map(entry: &MapEntry) -> Result<(MapPicture, Option<String>), String> {
        if let Some(ref lp) = entry.local_path {
            let file = std::fs::File::open(lp).map_err(|e| format!("Не удалось открыть файл схемы: {e}"))?;
            let bytes = read_limited(file, MAX_MAP_BYTES)?;
            let pic = decode_map(&bytes)?;
            return Ok((pic, image_md5(&bytes)));
        }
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
pub(super) fn hens_full_res_url(url: &str) -> Option<String> {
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

pub(super) fn image_md5(bytes: &[u8]) -> Option<String> {
    use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_MD5_ALG_HANDLE};
    let mut checksum = [0; 16];
    u32::try_from(bytes.len()).ok()?;
    // The predefined handle needs no cleanup. MD5 writes exactly 16 bytes.
    unsafe { BCryptHash(BCRYPT_MD5_ALG_HANDLE, None, bytes, &mut checksum) }.is_ok()
        .then(|| checksum.iter().map(|byte| format!("{byte:02x}")).collect())
}

pub(super) fn load_cached_image(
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

pub(super) fn url_sidecar_path(local: &Path) -> PathBuf {
    let mut os = local.as_os_str().to_os_string();
    os.push(".url");
    PathBuf::from(os)
}

pub(super) fn load_cached_url_image(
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

