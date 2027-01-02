use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::config::{Config, UiLang};

use super::timer::{ChaseBreakdown, ChaseResult};

/// Maximum number of completed matches retained in `pablo_history.json` (newest first).
pub const MAX_PABLO_MATCH_HISTORY: usize = 200;

/// Sanity cap (24h) on a single persisted chase duration to reject overflow / corrupt JSON floats.
const MAX_CHASE_DURATION_SEC: f64 = 86_400.0;

const CURRENT_SCHEMA_VERSION: u32 = 1;

fn is_false(v: &bool) -> bool {
    !*v
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn default_version() -> u32 {
    CURRENT_SCHEMA_VERSION
}

fn default_next_id() -> u64 {
    1
}

/// Bilingual detected map name for a match (`en` canonical + optional `ru` localized title).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MatchMapName {
    pub en: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ru: Option<String>,
}

impl MatchMapName {
    pub fn new(en: impl Into<String>, ru: Option<String>) -> Option<Self> {
        let en = en.into().trim().to_owned();
        let ru = ru.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
        if en.is_empty() {
            return ru.map(|r| Self { en: r, ru: None });
        }
        let ru = ru.filter(|r| !r.eq_ignore_ascii_case(&en));
        Some(Self { en, ru })
    }

    pub fn display(&self, lang: UiLang) -> &str {
        if lang.is_en() {
            if !self.en.is_empty() {
                &self.en
            } else {
                self.ru.as_deref().unwrap_or("")
            }
        } else {
            self.ru
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&self.en)
        }
    }

    pub fn same_map(&self, other: &Self) -> bool {
        let a = if !self.en.is_empty() {
            self.en.as_str()
        } else {
            self.ru.as_deref().unwrap_or("")
        };
        let b = if !other.en.is_empty() {
            other.en.as_str()
        } else {
            other.ru.as_deref().unwrap_or("")
        };
        !a.is_empty() && crate::map_overlay::fold(a) == crate::map_overlay::fold(b)
    }
}

/// Single accepted (non-false) chase recorded inside a match.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PabloChaseRecord {
    pub duration_sec: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_first_hit_sec: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_first_hit_sec: Option<f64>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub ended_in_down: bool,
}

impl Default for PabloChaseRecord {
    fn default() -> Self {
        Self {
            duration_sec: 0.0,
            before_first_hit_sec: None,
            after_first_hit_sec: None,
            ended_in_down: false,
        }
    }
}

impl PabloChaseRecord {
    pub fn from_chase_result(result: ChaseResult) -> Option<Self> {
        if !result.total_sec.is_finite()
            || result.total_sec <= 0.0
            || result.total_sec > MAX_CHASE_DURATION_SEC
        {
            return None;
        }
        let duration_sec = round2(result.total_sec);
        if !duration_sec.is_finite() || duration_sec <= 0.0 {
            return None;
        }
        let (before_first_hit_sec, after_first_hit_sec, ended_in_down) = match result.breakdown {
            Some(ChaseBreakdown::FirstHit { before_sec, after_sec })
                if before_sec.is_finite()
                    && after_sec.is_finite()
                    && before_sec >= 0.0
                    && after_sec >= 0.0
                    && before_sec <= result.total_sec + 0.01 =>
            {
                let before = round2(before_sec).clamp(0.0, duration_sec);
                let after = round2((duration_sec - before).max(0.0));
                (Some(before), Some(after), false)
            }
            Some(ChaseBreakdown::Down) => (None, None, true),
            _ => (None, None, false),
        };
        Some(Self {
            duration_sec,
            before_first_hit_sec,
            after_first_hit_sec,
            ended_in_down,
        })
    }

    pub fn sanitize(&mut self) -> bool {
        if !self.duration_sec.is_finite()
            || self.duration_sec <= 0.0
            || self.duration_sec > MAX_CHASE_DURATION_SEC
        {
            return false;
        }
        self.duration_sec = round2(self.duration_sec);
        if !self.duration_sec.is_finite() || self.duration_sec <= 0.0 {
            return false;
        }
        match (self.before_first_hit_sec, self.after_first_hit_sec) {
            (Some(b), Some(a))
                if b.is_finite()
                    && a.is_finite()
                    && b >= 0.0
                    && a >= 0.0
                    && b <= self.duration_sec + 0.01 =>
            {
                let before = round2(b).clamp(0.0, self.duration_sec);
                self.before_first_hit_sec = Some(before);
                self.after_first_hit_sec = Some(round2((self.duration_sec - before).max(0.0)));
            }
            (Some(b), None) if b.is_finite() && b >= 0.0 && b <= self.duration_sec + 0.01 => {
                let before = round2(b).clamp(0.0, self.duration_sec);
                self.before_first_hit_sec = Some(before);
                self.after_first_hit_sec = Some(round2((self.duration_sec - before).max(0.0)));
            }
            _ => {
                self.before_first_hit_sec = None;
                self.after_first_hit_sec = None;
            }
        }
        true
    }
}

/// Persisted statistics for one completed match in Pablo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PabloMatchRecord {
    pub id: u64,
    pub played_at_unix_sec: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map_name_en: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map_name_ru: Option<String>,
    pub chase_count: usize,
    pub total_chase_sec: f64,
    pub avg_chase_sec: f64,
    pub longest_chase_sec: f64,
    pub chases: Vec<PabloChaseRecord>,
}

impl Default for PabloMatchRecord {
    fn default() -> Self {
        Self {
            id: 0,
            played_at_unix_sec: 0,
            map_name_en: None,
            map_name_ru: None,
            chase_count: 0,
            total_chase_sec: 0.0,
            avg_chase_sec: 0.0,
            longest_chase_sec: 0.0,
            chases: Vec::new(),
        }
    }
}

impl PabloMatchRecord {
    pub fn from_match(
        id: u64,
        played_at_unix_sec: u64,
        map: Option<MatchMapName>,
        chases: &[ChaseResult],
    ) -> Option<Self> {
        let records: Vec<PabloChaseRecord> = chases
            .iter()
            .copied()
            .filter_map(PabloChaseRecord::from_chase_result)
            .collect();
        if records.is_empty() {
            return None;
        }
        let (map_name_en, map_name_ru) = match map {
            Some(m) => {
                let en = (!m.en.trim().is_empty()).then(|| m.en.trim().to_owned());
                let ru = m.ru.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
                (en, ru)
            }
            None => (None, None),
        };
        let mut rec = Self {
            id,
            played_at_unix_sec,
            map_name_en,
            map_name_ru,
            chase_count: 0,
            total_chase_sec: 0.0,
            avg_chase_sec: 0.0,
            longest_chase_sec: 0.0,
            chases: records,
        };
        rec.recompute_stats().then_some(rec)
    }

    pub fn recompute_stats(&mut self) -> bool {
        self.map_name_en = self
            .map_name_en
            .take()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        self.map_name_ru = self
            .map_name_ru
            .take()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        self.chases.retain_mut(PabloChaseRecord::sanitize);
        if self.chases.is_empty() {
            self.chase_count = 0;
            self.total_chase_sec = 0.0;
            self.avg_chase_sec = 0.0;
            self.longest_chase_sec = 0.0;
            return false;
        }
        let count = self.chases.len();
        let total: f64 = self.chases.iter().map(|c| c.duration_sec).sum();
        let longest: f64 = self
            .chases
            .iter()
            .map(|c| c.duration_sec)
            .fold(0.0_f64, f64::max);
        self.chase_count = count;
        self.total_chase_sec = round2(total);
        self.avg_chase_sec = round2(total / count as f64);
        self.longest_chase_sec = round2(longest);
        true
    }

    pub fn map_display(&self, lang: UiLang) -> Option<&str> {
        if lang.is_en() {
            self.map_name_en
                .as_deref()
                .filter(|s| !s.is_empty())
                .or_else(|| self.map_name_ru.as_deref().filter(|s| !s.is_empty()))
        } else {
            self.map_name_ru
                .as_deref()
                .filter(|s| !s.is_empty())
                .or_else(|| self.map_name_en.as_deref().filter(|s| !s.is_empty()))
        }
    }

    pub fn formatted_datetime(&self, lang: UiLang) -> String {
        format_unix_local(self.played_at_unix_sec, lang)
    }
}

#[derive(Debug, Clone, PartialEq)]
enum PendingHistoryOp {
    Record(PabloMatchRecord),
    Remove(u64),
    RemoveLocal(u64),
    Clear,
}

/// Persistent store of completed Pablo matches (newest first).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PabloMatchHistory {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default = "default_next_id")]
    pub next_id: u64,
    #[serde(default)]
    pub matches: Vec<PabloMatchRecord>,
    /// Runtime-only safeguard: inhibits overwriting `pablo_history.json` while the primary file
    /// hit a transient I/O / sharing lock on startup. Cleared once the primary file can be read
    /// and reconciled with any session-local mutations.
    #[serde(skip)]
    pub save_inhibited_read_error: bool,
    #[serde(skip)]
    inhibited_source_path: Option<PathBuf>,
    #[serde(skip)]
    next_recovery_op_seq: u64,
    #[serde(skip)]
    pending_recovery_ops: Vec<(u64, PendingHistoryOp)>,
}

impl Default for PabloMatchHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl PabloMatchHistory {
    const READ_ERROR_INHIBIT_MSG: &'static str =
        "Сохранение истории матчей приостановлено: исходный файл временно недоступен для чтения";

    pub fn new() -> Self {
        Self {
            version: CURRENT_SCHEMA_VERSION,
            next_id: 1,
            matches: Vec::new(),
            save_inhibited_read_error: false,
            inhibited_source_path: None,
            next_recovery_op_seq: 0,
            pending_recovery_ops: Vec::new(),
        }
    }

    pub fn file_path() -> PathBuf {
        Config::app_dir().join("pablo_history.json")
    }

    fn sidecar_path(path: &Path, suffix: &str) -> PathBuf {
        let mut os = path.as_os_str().to_os_string();
        os.push(suffix);
        PathBuf::from(os)
    }

    fn read_with_retry(path: &Path) -> std::io::Result<Vec<u8>> {
        let mut last_err = None;
        for attempt in 0..4 {
            match fs::read(path) {
                Ok(bytes) => return Ok(bytes),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(e),
                Err(e) => {
                    last_err = Some(e);
                    std::thread::sleep(Duration::from_millis(25 * (attempt + 1)));
                }
            }
        }
        Err(last_err.unwrap_or_else(|| std::io::Error::other("pablo history read failed")))
    }

    fn parse_bytes(bytes: &[u8]) -> Result<Self, String> {
        let raw = std::str::from_utf8(bytes)
            .map_err(|e| format!("invalid UTF-8 in pablo history: {e}"))?;
        Self::parse_raw(raw)
    }

    fn parse_raw(raw: &str) -> Result<Self, String> {
        let clean = raw.trim_start_matches('\u{FEFF}').trim();
        if !clean.starts_with('{') {
            return Err("pablo history root must be a JSON object".into());
        }
        let mut parsed: Self = serde_json::from_str(clean).map_err(|e| e.to_string())?;
        parsed.sanitize();
        Ok(parsed)
    }

    pub fn load() -> Self {
        Self::load_from(&Self::file_path())
    }

    pub fn load_from(path: &Path) -> Self {
        let bak_path = Self::sidecar_path(path, ".bak");
        let try_backup = |reason: &str, io_failure: bool| -> Self {
            crate::log_step(&format!(
                "PABLO HISTORY RECOVERY ({reason}): trying backup {:?}",
                bak_path
            ));
            if let Ok(bak_bytes) = Self::read_with_retry(&bak_path) {
                if let Ok(mut parsed) = Self::parse_bytes(&bak_bytes) {
                    if io_failure {
                        parsed.save_inhibited_read_error = true;
                        parsed.inhibited_source_path = Some(path.to_path_buf());
                    }
                    return parsed;
                }
            }
            let mut fallback = Self::new();
            if io_failure {
                fallback.save_inhibited_read_error = true;
                fallback.inhibited_source_path = Some(path.to_path_buf());
            }
            fallback
        };

        match Self::read_with_retry(path) {
            Ok(bytes) => match Self::parse_bytes(&bytes) {
                Ok(parsed) => parsed,
                Err(err) => {
                    let corrupt = Self::sidecar_path(path, ".corrupt");
                    let _ = fs::copy(path, &corrupt);
                    try_backup(&format!("parse error: {err}"), false)
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if bak_path.exists() {
                    try_backup("main pablo_history.json missing", false)
                } else {
                    Self::new()
                }
            }
            Err(e) => try_backup(&format!("io error: {e}"), true),
        }
    }

    pub fn last_recovery_op_seq(&self) -> u64 {
        self.next_recovery_op_seq
    }

    /// Replays session-local operations recorded after `min_op_seq` onto `target`, updating
    /// `local_to_disk_ids` so deletions of session-local records always target their reassigned
    /// disk IDs and never collide with previously unread disk matches.
    pub fn replay_ops_since_with_map(
        &self,
        target: &mut Self,
        min_op_seq: u64,
        local_to_disk_ids: &mut HashMap<u64, u64>,
    ) {
        for (seq, op) in &self.pending_recovery_ops {
            if *seq <= min_op_seq {
                continue;
            }
            match op {
                PendingHistoryOp::Clear => {
                    target.matches.clear();
                    local_to_disk_ids.clear();
                }
                PendingHistoryOp::Remove(id) => {
                    target.matches.retain(|m| m.id != *id);
                }
                PendingHistoryOp::RemoveLocal(local_id) => {
                    if let Some(disk_id) = local_to_disk_ids.remove(local_id) {
                        target.matches.retain(|m| m.id != disk_id);
                    }
                }
                PendingHistoryOp::Record(rec) => {
                    let local_id = rec.id;
                    let mut rec = rec.clone();
                    if rec.recompute_stats() {
                        let id = target.next_id.max(1);
                        rec.id = id;
                        target.next_id = id.saturating_add(1);
                        local_to_disk_ids.insert(local_id, id);
                        target.matches.insert(0, rec);
                        target.matches.truncate(MAX_PABLO_MATCH_HISTORY);
                    }
                }
            }
        }
        target.sanitize();
    }

    /// Retries reading the previously locked primary file and merges any session-local mutations
    /// newer than `min_op_seq`, clearing `save_inhibited_read_error` once accessible.
    pub fn reconcile_inhibited_for_save_since_with_map(
        &self,
        path: &Path,
        min_op_seq: u64,
        local_to_disk_ids: &mut HashMap<u64, u64>,
    ) -> Result<Self, String> {
        let source_path = self.inhibited_source_path.as_deref().unwrap_or(path);
        let bak_path = Self::sidecar_path(source_path, ".bak");
        let load_backup_or_new = || -> Self {
            if let Ok(bak_bytes) = Self::read_with_retry(&bak_path) {
                if let Ok(parsed) = Self::parse_bytes(&bak_bytes) {
                    return parsed;
                }
            }
            Self::new()
        };
        let mut base = match Self::read_with_retry(source_path) {
            Ok(bytes) => match Self::parse_bytes(&bytes) {
                Ok(parsed) => parsed,
                Err(_) => {
                    let corrupt = Self::sidecar_path(source_path, ".corrupt");
                    let _ = fs::copy(source_path, &corrupt);
                    load_backup_or_new()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if bak_path.exists() {
                    load_backup_or_new()
                } else {
                    Self::new()
                }
            }
            Err(_) => return Err(Self::READ_ERROR_INHIBIT_MSG.to_owned()),
        };
        self.replay_ops_since_with_map(&mut base, min_op_seq, local_to_disk_ids);
        base.save_inhibited_read_error = false;
        base.inhibited_source_path = None;
        base.next_recovery_op_seq = 0;
        base.pending_recovery_ops.clear();
        Ok(base)
    }

    /// Attempts to recover from a transient startup read lock in place, merging any session-local
    /// mutations onto the now-readable primary file and clearing `save_inhibited_read_error`.
    #[cfg(test)]
    pub fn try_recover_from_read_error(&mut self, path: &Path) -> Result<bool, String> {
        if !self.save_inhibited_read_error {
            return Ok(false);
        }
        let mut id_map = HashMap::new();
        let reconciled = self.reconcile_inhibited_for_save_since_with_map(path, 0, &mut id_map)?;
        *self = reconciled;
        Ok(true)
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        let mut to_save = if self.save_inhibited_read_error {
            let mut id_map = HashMap::new();
            self.reconcile_inhibited_for_save_since_with_map(path, 0, &mut id_map)?
        } else {
            self.clone()
        };
        to_save.sanitize();
        let bytes = serde_json::to_vec_pretty(&to_save).map_err(|e| e.to_string())?;
        let dir = path.parent().unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;

        if let Ok(prev) = fs::read(path) {
            if prev.as_slice() == bytes.as_slice() {
                return Ok(());
            }
            if Self::parse_bytes(&prev).is_ok() {
                let bak = Self::sidecar_path(path, ".bak");
                let bak_same = fs::read(&bak).is_ok_and(|b| b.as_slice() == prev.as_slice());
                if !bak_same {
                    for attempt in 0..3 {
                        if let Ok(mut btmp) = tempfile::NamedTempFile::new_in(dir) {
                            if btmp.as_file_mut().write_all(&prev).is_ok()
                                && btmp.as_file_mut().flush().is_ok()
                                && btmp.as_file().sync_all().is_ok()
                                && btmp.persist(&bak).is_ok()
                            {
                                break;
                            }
                        }
                        std::thread::sleep(Duration::from_millis(20 * (attempt + 1)));
                    }
                }
            }
        }

        let mut last_err = String::new();
        for attempt in 0..5 {
            let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
            tmp.as_file_mut()
                .write_all(&bytes)
                .map_err(|e| e.to_string())?;
            tmp.as_file_mut().flush().map_err(|e| e.to_string())?;
            tmp.as_file().sync_all().map_err(|e| e.to_string())?;
            match tmp.persist(path) {
                Ok(_) => return Ok(()),
                Err(e) => {
                    last_err = e.to_string();
                    std::thread::sleep(Duration::from_millis(30 * (attempt + 1)));
                }
            }
        }
        Err(last_err)
    }

    pub fn sanitize(&mut self) {
        self.version = CURRENT_SCHEMA_VERSION;
        self.matches.retain_mut(PabloMatchRecord::recompute_stats);
        self.matches.truncate(MAX_PABLO_MATCH_HISTORY);

        let max_existing = self.matches.iter().map(|m| m.id).max().unwrap_or(0);
        let mut next = self.next_id.max(max_existing.saturating_add(1)).max(1);
        let mut seen = HashSet::with_capacity(self.matches.len());
        for m in &mut self.matches {
            if m.id == 0 || !seen.insert(m.id) {
                m.id = next;
                next = next.saturating_add(1);
                seen.insert(m.id);
            }
        }
        self.next_id = next.max(1);
    }

    pub fn record_match_at(
        &mut self,
        played_at_unix_sec: u64,
        map: Option<MatchMapName>,
        chases: &[ChaseResult],
    ) -> Option<&PabloMatchRecord> {
        let id = self.next_id.max(1);
        let record = PabloMatchRecord::from_match(id, played_at_unix_sec, map, chases)?;
        self.next_id = id.saturating_add(1);
        if self.save_inhibited_read_error {
            self.next_recovery_op_seq = self.next_recovery_op_seq.saturating_add(1);
            self.pending_recovery_ops
                .push((self.next_recovery_op_seq, PendingHistoryOp::Record(record.clone())));
        }
        self.matches.insert(0, record);
        self.matches.truncate(MAX_PABLO_MATCH_HISTORY);
        self.matches.first()
    }

    pub fn remove_match(&mut self, id: u64) -> bool {
        let before = self.matches.len();
        self.matches.retain(|m| m.id != id);
        let removed = self.matches.len() != before;
        if removed && self.save_inhibited_read_error {
            // Append an immutable monotonic op (`RemoveLocal` vs `Remove`) instead of mutating
            // earlier ops so concurrent background recovery passes (`min_op_seq`) never lose
            // deletions of session-local records and never collide with unread disk IDs.
            let last_clear_idx = self
                .pending_recovery_ops
                .iter()
                .rposition(|(_, op)| matches!(op, PendingHistoryOp::Clear));
            let search_from = last_clear_idx.map_or(0, |i| i + 1);
            let is_session_local = self.pending_recovery_ops[search_from..].iter().any(|(_, op)| {
                matches!(op, PendingHistoryOp::Record(rec) if rec.id == id)
            });
            self.next_recovery_op_seq = self.next_recovery_op_seq.saturating_add(1);
            let op = if is_session_local {
                PendingHistoryOp::RemoveLocal(id)
            } else {
                PendingHistoryOp::Remove(id)
            };
            self.pending_recovery_ops
                .push((self.next_recovery_op_seq, op));
        }
        removed
    }

    pub fn clear(&mut self) -> bool {
        if self.matches.is_empty() {
            return false;
        }
        self.matches.clear();
        if self.save_inhibited_read_error {
            self.next_recovery_op_seq = self.next_recovery_op_seq.saturating_add(1);
            self.pending_recovery_ops.clear();
            self.pending_recovery_ops
                .push((self.next_recovery_op_seq, PendingHistoryOp::Clear));
        }
        true
    }
}

#[link(name = "kernel32")]
extern "system" {
    fn FileTimeToSystemTime(
        lpfiletime: *const windows::Win32::Foundation::FILETIME,
        lpsystemtime: *mut windows::Win32::Foundation::SYSTEMTIME,
    ) -> i32;
    fn SystemTimeToTzSpecificLocalTime(
        lptimezoneinformation: *const core::ffi::c_void,
        lpuniversaltime: *const windows::Win32::Foundation::SYSTEMTIME,
        lplocaltime: *mut windows::Win32::Foundation::SYSTEMTIME,
    ) -> i32;
}

/// Converts Unix epoch seconds to local calendar `(year, month, day, hour, minute)` via Win32
/// timezone API (respecting historical DST), falling back to pure-Rust UTC conversion.
pub(crate) fn unix_sec_to_local_ymdhm(unix_sec: u64) -> (i32, u32, u32, u32, u32) {
    const WINDOWS_EPOCH_DIFF_SECS: u64 = 11_644_473_600;
    if let Some(ticks) = unix_sec
        .checked_add(WINDOWS_EPOCH_DIFF_SECS)
        .and_then(|s| s.checked_mul(10_000_000))
    {
        let ft = windows::Win32::Foundation::FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        let mut utc_st = windows::Win32::Foundation::SYSTEMTIME::default();
        let mut local_st = windows::Win32::Foundation::SYSTEMTIME::default();
        let ok = unsafe {
            FileTimeToSystemTime(&ft, &mut utc_st) != 0
                && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc_st, &mut local_st) != 0
        };
        if ok && (1..=12).contains(&local_st.wMonth) && (1..=31).contains(&local_st.wDay) {
            return (
                i32::from(local_st.wYear),
                u32::from(local_st.wMonth),
                u32::from(local_st.wDay),
                u32::from(local_st.wHour),
                u32::from(local_st.wMinute),
            );
        }
    }
    unix_sec_to_utc_ymdhm(unix_sec)
}

/// Pure-Rust Howard Hinnant civil-from-days UTC calendar conversion (fallback & test reference).
pub(crate) fn unix_sec_to_utc_ymdhm(unix_sec: u64) -> (i32, u32, u32, u32, u32) {
    let days = (unix_sec / 86_400) as i64;
    let secs_of_day = (unix_sec % 86_400) as u32;
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;

    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = (y + i64::from(m <= 2)) as i32;
    (year, m as u32, d as u32, hour, minute)
}

pub fn format_unix_local(unix_sec: u64, lang: UiLang) -> String {
    let (year, month, day, hour, minute) = unix_sec_to_local_ymdhm(unix_sec);
    if lang.is_en() {
        format!("{year:04}-{month:02}-{day:02} · {hour:02}:{minute:02}")
    } else {
        format!("{day:02}.{month:02}.{year:04} · {hour:02}:{minute:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_record_computes_count_total_average_longest_and_breakdowns() {
        let chases = vec![
            ChaseResult {
                total_sec: 42.345,
                breakdown: Some(ChaseBreakdown::FirstHit {
                    before_sec: 24.124,
                    after_sec: 18.221,
                }),
            },
            ChaseResult {
                total_sec: 18.5,
                breakdown: Some(ChaseBreakdown::Down),
            },
            ChaseResult {
                total_sec: 61.155,
                breakdown: None,
            },
        ];
        let map = MatchMapName::new(
            "Midwich Elementary School",
            Some("Начальная школа Мидвича".into()),
        );
        let rec = PabloMatchRecord::from_match(7, 1_770_000_000, map, &chases).unwrap();
        assert_eq!(rec.id, 7);
        assert_eq!(rec.played_at_unix_sec, 1_770_000_000);
        assert_eq!(rec.map_display(UiLang::En), Some("Midwich Elementary School"));
        assert_eq!(rec.map_display(UiLang::Ru), Some("Начальная школа Мидвича"));
        assert_eq!(rec.chase_count, 3);
        assert_eq!(rec.chases.len(), 3);
        assert_eq!(rec.chases[0].duration_sec, 42.35);
        assert_eq!(rec.chases[0].before_first_hit_sec, Some(24.12));
        assert_eq!(rec.chases[0].after_first_hit_sec, Some(18.23));
        assert!(!rec.chases[0].ended_in_down);
        assert_eq!(rec.chases[1].duration_sec, 18.5);
        assert_eq!(rec.chases[1].before_first_hit_sec, None);
        assert_eq!(rec.chases[1].after_first_hit_sec, None);
        assert!(rec.chases[1].ended_in_down);
        assert_eq!(rec.chases[2].duration_sec, 61.16);
        assert_eq!(rec.chases[2].before_first_hit_sec, None);
        assert!(!rec.chases[2].ended_in_down);
        assert_eq!(rec.total_chase_sec, 122.01);
        assert_eq!(rec.avg_chase_sec, 40.67);
        assert_eq!(rec.longest_chase_sec, 61.16);
    }

    #[test]
    fn match_record_rejects_empty_or_invalid_chase_lists() {
        assert!(PabloMatchRecord::from_match(1, 100, None, &[]).is_none());
        let bad = [
            ChaseResult { total_sec: 0.0, breakdown: None },
            ChaseResult { total_sec: -3.0, breakdown: None },
            ChaseResult { total_sec: f64::NAN, breakdown: None },
            ChaseResult { total_sec: f64::INFINITY, breakdown: None },
        ];
        assert!(PabloMatchRecord::from_match(1, 100, None, &bad).is_none());
    }

    #[test]
    fn history_roundtrip_persists_across_restarts_and_recovers_from_corrupt_primary() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pablo_history.json");

        // Fresh load on missing file yields empty history.
        let mut h = PabloMatchHistory::load_from(&path);
        assert!(h.matches.is_empty());

        // Record Match 1 (no map) and save.
        h.record_match_at(
            1_760_000_000,
            None,
            &[ChaseResult {
                total_sec: 25.0,
                breakdown: Some(ChaseBreakdown::FirstHit {
                    before_sec: 14.0,
                    after_sec: 11.0,
                }),
            }],
        );
        h.save_to(&path).unwrap();

        // Record Match 2 (with bilingual map) and save -> creates .bak of Match 1 and updates primary.
        h.record_match_at(
            1_760_001_000,
            MatchMapName::new("Coal Tower", Some("Угольная башня".into())),
            &[
                ChaseResult { total_sec: 30.0, breakdown: None },
                ChaseResult { total_sec: 50.0, breakdown: Some(ChaseBreakdown::Down) },
            ],
        );
        h.save_to(&path).unwrap();

        // Simulated restart: load from disk -> newest first, all fields preserved!
        let reloaded = PabloMatchHistory::load_from(&path);
        assert_eq!(reloaded.matches.len(), 2);
        assert_eq!(reloaded.matches[0].map_display(UiLang::Ru), Some("Угольная башня"));
        assert_eq!(reloaded.matches[0].map_display(UiLang::En), Some("Coal Tower"));
        assert_eq!(reloaded.matches[0].chase_count, 2);
        assert_eq!(reloaded.matches[0].total_chase_sec, 80.0);
        assert_eq!(reloaded.matches[0].avg_chase_sec, 40.0);
        assert_eq!(reloaded.matches[0].longest_chase_sec, 50.0);
        assert_eq!(reloaded.matches[1].map_display(UiLang::Ru), None);
        assert_eq!(reloaded.matches[1].chases[0].before_first_hit_sec, Some(14.0));
        assert_eq!(reloaded.matches[1].chases[0].after_first_hit_sec, Some(11.0));

        // Save once more after adding Match 3 so .bak has 2 matches, then corrupt primary -> recovers .bak!
        let mut h2 = reloaded;
        h2.record_match_at(1_760_002_000, None, &[ChaseResult { total_sec: 12.0, breakdown: None }]);
        h2.save_to(&path).unwrap();
        fs::write(&path, "{ corrupt json").unwrap();
        let recovered = PabloMatchHistory::load_from(&path);
        assert_eq!(recovered.matches.len(), 2);
        assert!(dir.path().join("pablo_history.json.corrupt").is_file());
    }

    #[test]
    fn history_sanitizes_bom_stale_stats_duplicate_ids_and_retention_cap() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pablo_history.json");
        let raw = "\u{FEFF}{\
            \"version\": 1,\
            \"next_id\": 1,\
            \"matches\": [\
                {\"id\": 5, \"played_at_unix_sec\": 1700000000, \"chase_count\": 99, \"total_chase_sec\": 999.0, \"avg_chase_sec\": 999.0, \"longest_chase_sec\": 999.0,\
                 \"chases\": [{\"duration_sec\": 10.0, \"before_first_hit_sec\": 4.0}, {\"duration_sec\": 20.0}]},\
                {\"id\": 5, \"played_at_unix_sec\": 1700000100, \"chases\": [{\"duration_sec\": 15.0}]},\
                {\"id\": 9, \"played_at_unix_sec\": 1700000200, \"chases\": [{\"duration_sec\": 0.0}]}\
            ]\
        }";
        fs::write(&path, raw).unwrap();
        let mut loaded = PabloMatchHistory::load_from(&path);
        // Empty/zero-duration match dropped, stats recomputed, duplicate id reassigned!
        assert_eq!(loaded.matches.len(), 2);
        assert_eq!(loaded.matches[0].chase_count, 2);
        assert_eq!(loaded.matches[0].total_chase_sec, 30.0);
        assert_eq!(loaded.matches[0].avg_chase_sec, 15.0);
        assert_eq!(loaded.matches[0].longest_chase_sec, 20.0);
        assert_eq!(loaded.matches[0].chases[0].before_first_hit_sec, Some(4.0));
        assert_eq!(loaded.matches[0].chases[0].after_first_hit_sec, Some(6.0));
        assert_ne!(loaded.matches[0].id, loaded.matches[1].id);
        assert!(loaded.next_id > loaded.matches[0].id.max(loaded.matches[1].id));

        // Retention cap enforced at MAX_PABLO_MATCH_HISTORY.
        for i in 0..(MAX_PABLO_MATCH_HISTORY + 15) {
            loaded.record_match_at(
                1_750_000_000 + i as u64,
                None,
                &[ChaseResult { total_sec: 10.0 + i as f64, breakdown: None }],
            );
        }
        assert_eq!(loaded.matches.len(), MAX_PABLO_MATCH_HISTORY);
        assert_eq!(
            loaded.matches[0].played_at_unix_sec,
            1_750_000_000 + (MAX_PABLO_MATCH_HISTORY + 14) as u64
        );
    }

    #[test]
    fn history_remove_and_clear_work_cleanly() {
        let mut h = PabloMatchHistory::new();
        let id1 = h.record_match_at(100, None, &[ChaseResult { total_sec: 10.0, breakdown: None }]).unwrap().id;
        let id2 = h.record_match_at(200, None, &[ChaseResult { total_sec: 20.0, breakdown: None }]).unwrap().id;
        assert!(h.remove_match(id1));
        assert!(!h.remove_match(id1));
        assert_eq!(h.matches.len(), 1);
        assert_eq!(h.matches[0].id, id2);
        assert!(h.clear());
        assert!(!h.clear());
        assert!(h.matches.is_empty());
    }

    #[test]
    fn utc_civil_and_local_datetime_formatting_are_valid() {
        assert_eq!(unix_sec_to_utc_ymdhm(0), (1970, 1, 1, 0, 0));
        assert_eq!(unix_sec_to_utc_ymdhm(951_782_400), (2000, 2, 29, 0, 0)); // leap day
        assert_eq!(unix_sec_to_utc_ymdhm(1_709_218_500), (2024, 2, 29, 14, 55)); // leap day
        let ru = format_unix_local(1_709_218_500, UiLang::Ru);
        let en = format_unix_local(1_709_218_500, UiLang::En);
        assert!(ru.contains('.') && ru.contains('·') && ru.contains(':'), "unexpected RU date: {ru}");
        assert!(en.contains('-') && en.contains('·') && en.contains(':'), "unexpected EN date: {en}");
    }

    #[test]
    fn pablo_history_file_path_is_isolated_from_real_appdata_in_tests() {
        let test_path = PabloMatchHistory::file_path();
        if let Some(real_appdata) = std::env::var_os("APPDATA").map(PathBuf::from) {
            let tmp = std::env::temp_dir();
            if !real_appdata.starts_with(&tmp) {
                let real_path = real_appdata.join("DBDOverlaySuite").join("pablo_history.json");
                assert_ne!(test_path, real_path, "Tests must never touch real APPDATA pablo_history.json!");
            }
        }
        // Verify default load() works cleanly against the isolated test app_dir.
        let loaded = PabloMatchHistory::load();
        assert_eq!(loaded.version, CURRENT_SCHEMA_VERSION);
    }

    #[test]
    fn first_hit_split_sums_to_duration_and_sanitize_rejects_overflow_and_inconsistent_splits() {
        // Rounding both halves independently must never exceed duration_sec (24.13 + 18.23 = 42.36 > 42.35!).
        let rec = PabloMatchRecord::from_match(
            1,
            1_770_000_000,
            None,
            &[ChaseResult {
                total_sec: 42.352,
                breakdown: Some(ChaseBreakdown::FirstHit {
                    before_sec: 24.126,
                    after_sec: 18.226,
                }),
            }],
        )
        .unwrap();
        let c = &rec.chases[0];
        assert_eq!(c.duration_sec, 42.35);
        assert_eq!(c.before_first_hit_sec, Some(24.13));
        assert_eq!(c.after_first_hit_sec, Some(18.22));
        assert!(
            ((c.before_first_hit_sec.unwrap() + c.after_first_hit_sec.unwrap()) - c.duration_sec)
                .abs()
                < 0.005,
            "before + after must equal duration_sec, got {:?}",
            c
        );

        // Tampered JSON: inconsistent split (25 + 25 on a 30s chase) and huge float that overflows round2 (1e307).
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pablo_history.json");
        let raw = r#"{
            "version": 1,
            "next_id": 1,
            "matches": [
                {"id": 1, "played_at_unix_sec": 1700000000, "chases": [
                    {"duration_sec": 30.0, "before_first_hit_sec": 25.0, "after_first_hit_sec": 25.0},
                    {"duration_sec": 1e307}
                ]}
            ]
        }"#;
        fs::write(&path, raw).unwrap();
        let loaded = PabloMatchHistory::load_from(&path);
        assert_eq!(loaded.matches.len(), 1);
        assert_eq!(loaded.matches[0].chases.len(), 1, "overflowing duration must be dropped");
        let ch = &loaded.matches[0].chases[0];
        assert_eq!(ch.before_first_hit_sec, Some(25.0));
        assert_eq!(ch.after_first_hit_sec, Some(5.0));
        assert!(loaded.matches[0].total_chase_sec.is_finite());
    }

    #[test]
    fn save_inhibited_read_error_protects_primary_and_localizes_for_en() {
        let dir = tempfile::tempdir().unwrap();
        let primary_dir = dir.path().join("pablo_history.json");
        // Creating a directory at the file path triggers a non-NotFound I/O error on read!
        fs::create_dir(&primary_dir).unwrap();
        let loaded = PabloMatchHistory::load_from(&primary_dir);
        assert!(
            loaded.save_inhibited_read_error,
            "non-NotFound read error must inhibit overwriting pablo_history.json"
        );
        let err = loaded.save_to(&dir.path().join("other.json")).unwrap_err();
        let en = crate::i18n::localize_status(&err, UiLang::En);
        assert!(
            !en.chars().any(|c| matches!(c, 'А'..='я' | 'Ё' | 'ё')),
            "EN save-inhibited error must not leak Cyrillic: '{en}'"
        );
    }

    #[test]
    fn invalid_utf8_primary_uses_corrupt_and_backup_recovery_without_read_inhibit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pablo_history.json");
        let bak_path = dir.path().join("pablo_history.json.bak");

        // Write valid backup with 2 matches.
        let mut seed = PabloMatchHistory::new();
        seed.record_match_at(
            1_760_000_000,
            MatchMapName::new("Coal Tower", Some("Угольная Башня".into())),
            &[ChaseResult { total_sec: 20.0, breakdown: None }],
        );
        seed.record_match_at(
            1_760_000_600,
            MatchMapName::new("Midwich Elementary School", None),
            &[ChaseResult { total_sec: 35.0, breakdown: None }],
        );
        seed.save_to(&bak_path).unwrap();

        // Corrupt primary with invalid UTF-8 bytes.
        fs::write(&path, [0xFF_u8, 0xFE, 0x00, 0x80, 0xC3, 0x28]).unwrap();

        let mut loaded = PabloMatchHistory::load_from(&path);
        assert!(
            !loaded.save_inhibited_read_error,
            "invalid UTF-8 must enter corrupt/backup recovery, NOT save-inhibit read error"
        );
        assert_eq!(loaded.matches.len(), 2);
        assert!(
            dir.path().join("pablo_history.json.corrupt").is_file(),
            "invalid UTF-8 primary must be preserved as .corrupt sidecar"
        );

        // Subsequent save must heal the primary file cleanly.
        loaded.record_match_at(
            1_760_001_200,
            None,
            &[ChaseResult { total_sec: 15.0, breakdown: None }],
        );
        loaded.save_to(&path).unwrap();
        let reloaded = PabloMatchHistory::load_from(&path);
        assert_eq!(reloaded.matches.len(), 3);
    }

    #[test]
    fn transient_startup_read_lock_recovers_reconciles_local_ops_and_persists_once_unlocked() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pablo_history.json");

        // Primary has [Match 2 (id=2), Match 1 (id=1)], while .bak has [Match 1 (id=1)].
        let mut disk = PabloMatchHistory::new();
        disk.record_match_at(
            1_760_000_100,
            MatchMapName::new("Coal Tower", None),
            &[ChaseResult { total_sec: 18.0, breakdown: None }],
        );
        disk.save_to(&path).unwrap();
        disk.record_match_at(
            1_760_000_200,
            MatchMapName::new("Midwich Elementary School", None),
            &[ChaseResult { total_sec: 28.0, breakdown: None }],
        );
        disk.save_to(&path).unwrap();

        // Hold an exclusive OS lock on primary during startup read (share_mode = 0).
        let lock_file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(&path)
            .unwrap();

        let mut loaded = PabloMatchHistory::load_from(&path);
        assert!(loaded.save_inhibited_read_error);
        assert_eq!(loaded.matches.len(), 1, "should fall back to .bak (Match 1) while locked");
        let bak_match1_id = loaded.matches[0].id;

        // Session-local mutations while still locked:
        // 1) Record Match 3 (gets temporary id=2 colliding with unread disk Match 2!)
        let m3_id = loaded
            .record_match_at(
                1_760_000_300,
                MatchMapName::new("The Game", None),
                &[ChaseResult { total_sec: 42.0, breakdown: None }],
            )
            .unwrap()
            .id;
        // 2) Record Match 4 and immediately delete it locally -> must NOT delete disk's Match 2!
        let m4_id = loaded
            .record_match_at(
                1_760_000_400,
                MatchMapName::new("Badham Preschool", None),
                &[ChaseResult { total_sec: 11.0, breakdown: None }],
            )
            .unwrap()
            .id;
        assert!(loaded.remove_match(m4_id));
        // 3) Delete pre-existing Match 1 from .bak view -> must remove Match 1 on disk too!
        assert!(loaded.remove_match(bak_match1_id));
        assert_ne!(m3_id, m4_id);

        // Saving while still locked must fail and leave primary untouched.
        assert!(loaded.save_to(&path).is_err());

        // Release OS lock -> recovery reconciles disk Match 2 + local Remove(1) + Record(Match 3)!
        drop(lock_file);
        assert!(loaded.try_recover_from_read_error(&path).unwrap());
        assert!(!loaded.save_inhibited_read_error);
        loaded.save_to(&path).unwrap();

        let reloaded = PabloMatchHistory::load_from(&path);
        assert_eq!(reloaded.matches.len(), 2, "expected [Match 3, Match 2], got {:?}", reloaded.matches);
        assert_eq!(reloaded.matches[0].map_display(UiLang::En), Some("The Game"));
        assert_eq!(reloaded.matches[0].total_chase_sec, 42.0);
        assert_eq!(reloaded.matches[1].map_display(UiLang::En), Some("Midwich Elementary School"));
        assert_eq!(reloaded.matches[1].total_chase_sec, 28.0);
        assert_ne!(reloaded.matches[0].id, reloaded.matches[1].id);
    }
}
