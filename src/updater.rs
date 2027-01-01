use std::fs;
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc, Arc,
};
use std::time::{Duration, Instant, SystemTime};

use semver::Version;
use serde::{Deserialize, Serialize};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, WAIT_OBJECT_0};
use windows::Win32::Security::Cryptography::{
    BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash, BCryptHashData, BCRYPT_HASH_HANDLE,
    BCRYPT_SHA256_ALG_HANDLE,
};
use windows::Win32::Storage::FileSystem::{
    MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
};
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = "https://github.com/locked72/DBDOverlayRust";
const LATEST: &str = "https://api.github.com/repos/locked72/DBDOverlayRust/releases/latest";
const RELEASES: &str = "https://api.github.com/repos/locked72/DBDOverlayRust/releases";
const RELEASES_PER_PAGE: usize = 100;
const MAX_RELEASE_PAGES: usize = 10;
const MAX_RELEASES_JSON: usize = 4 * 1024 * 1024;
const ASSET: &str = "DBDOverlaySuite-Portable.zip";
const MAX_ZIP: u64 = 128 * 1024 * 1024;
const STAGE_PREFIX: &str = ".dbd-overlay-update-";
const EXE: &str = "DBDOverlaySuite.exe";
const HELPER: &str = "update-helper.exe";
const VERSION_FILE: &str = "portable-version.txt";
const MANAGED: &[&str] = &["assets", "README.md", "run-admin.bat", VERSION_FILE];
const TRANSACTION: &str = "transaction.json";
const ROLLBACK_MARKER: &str = "rollback";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationKind {
    Update,
    Rollback,
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    body: Option<String>,
    assets: Vec<GitHubAsset>,
}

#[derive(Deserialize)]
struct GitHubAsset {
    name: String,
    state: String,
    size: u64,
    digest: Option<String>,
}

pub struct Release {
    pub version: Version,
    pub notes: String,
    pub size: u64,
    url: String,
    digest: String,
}

pub enum Status {
    Idle,
    Checking,
    CheckingRollback,
    Current,
    NoRelease,
    NoPreviousRelease,
    Available(Release),
    RollbackAvailable(Release),
    Downloading(Arc<AtomicU64>, u64),
    Restarting,
    Installed,
    RolledBack,
    Error(String),
}

enum Event {
    Checked(Result<Check, String>),
    Prepared(Result<tempfile::TempDir, String>),
}

enum Check {
    NoRelease,
    Current,
    Available(Release),
    NoPreviousRelease,
    RollbackAvailable(Release),
}

pub struct Updater {
    pub status: Status,
    receiver: Option<mpsc::Receiver<Event>>,
    silent_check: bool,
    active_op: OperationKind,
    target_version: Option<Version>,
    #[cfg(test)]
    test_skip_helper_spawn: bool,
}

impl Updater {
    pub fn new(status: Status) -> Self {
        let active_op = match &status {
            Status::CheckingRollback
            | Status::NoPreviousRelease
            | Status::RollbackAvailable(_)
            | Status::RolledBack => OperationKind::Rollback,
            Status::Error(msg) if msg.starts_with("Откат") => OperationKind::Rollback,
            _ => OperationKind::Update,
        };
        let target_version = match &status {
            Status::Available(r) | Status::RollbackAvailable(r) => Some(r.version.clone()),
            _ => None,
        };
        Self {
            status,
            receiver: None,
            silent_check: false,
            active_op,
            target_version,
            #[cfg(test)]
            test_skip_helper_spawn: false,
        }
    }

    pub fn target_version(&self) -> Option<&Version> {
        match &self.status {
            Status::Available(r) | Status::RollbackAvailable(r) => Some(&r.version),
            Status::Downloading(..) | Status::Restarting | Status::Error(_) => {
                self.target_version.as_ref()
            }
            _ => None,
        }
    }

    #[cfg(test)]
    pub fn set_test_target_version(&mut self, version: &str) {
        self.target_version = Some(Version::parse(version).expect("valid test target semver"));
    }

    #[cfg(test)]
    pub fn arm_test_prepared_op(&mut self, op: OperationKind) {
        let (tx, rx) = mpsc::channel();
        let stage = tempfile::tempdir().expect("create test update stage");
        tx.send(Event::Prepared(Ok(stage))).unwrap();
        self.status = Status::Downloading(Arc::new(AtomicU64::new(10)), 10);
        self.receiver = Some(rx);
        self.silent_check = false;
        self.active_op = op;
        self.test_skip_helper_spawn = true;
    }

    #[cfg(test)]
    pub fn arm_test_failed_op(&mut self, op: OperationKind) {
        let (tx, rx) = mpsc::channel();
        let stage = tempfile::tempdir().expect("create test update stage");
        tx.send(Event::Prepared(Ok(stage))).unwrap();
        self.status = Status::Downloading(Arc::new(AtomicU64::new(10)), 10);
        self.receiver = Some(rx);
        self.silent_check = false;
        self.active_op = op;
        self.test_skip_helper_spawn = false;
    }

    pub fn is_rollback(&self) -> bool {
        self.active_op == OperationKind::Rollback
    }

    pub fn check(&mut self, context: egui::Context) {
        if matches!(self.status, Status::Downloading(..) | Status::Restarting) {
            return;
        }
        self.silent_check = false;
        self.active_op = OperationKind::Update;
        self.target_version = None;
        self.status = Status::Checking;
        let (tx, rx) = mpsc::channel();
        self.receiver = Some(rx);
        std::thread::spawn(move || {
            crate::set_background_thread_priority(true);
            let _ = tx.send(Event::Checked(check_release()));
            context.request_repaint();
        });
    }

    /// Runs a quiet background release check on app startup.
    /// Only surfaces an update if a newer release is actually available;
    /// offline/network errors stay silent in the log instead of showing an error banner.
    pub fn check_silent(&mut self, context: egui::Context) {
        if !matches!(self.status, Status::Idle) || self.receiver.is_some() {
            return;
        }
        self.silent_check = true;
        self.active_op = OperationKind::Update;
        self.target_version = None;
        let (tx, rx) = mpsc::channel();
        self.receiver = Some(rx);
        std::thread::spawn(move || {
            crate::set_background_thread_priority(true);
            let _ = tx.send(Event::Checked(check_release()));
            context.request_repaint();
        });
    }

    /// Looks up the latest compatible stable release strictly older than `VERSION` on GitHub.
    pub fn check_rollback(&mut self, context: egui::Context) {
        if matches!(self.status, Status::Downloading(..) | Status::Restarting) {
            return;
        }
        self.silent_check = false;
        self.active_op = OperationKind::Rollback;
        self.target_version = None;
        self.status = Status::CheckingRollback;
        let (tx, rx) = mpsc::channel();
        self.receiver = Some(rx);
        std::thread::spawn(move || {
            crate::set_background_thread_priority(true);
            let _ = tx.send(Event::Checked(check_previous_release()));
            context.request_repaint();
        });
    }

    pub fn cancel_rollback(&mut self) {
        if matches!(self.status, Status::RollbackAvailable(_)) {
            self.status = Status::Idle;
            self.active_op = OperationKind::Update;
            self.target_version = None;
        }
    }

    pub fn download(&mut self, context: egui::Context) {
        self.silent_check = false;
        let Status::Available(release) = std::mem::replace(&mut self.status, Status::Idle) else {
            return;
        };
        self.start_download(release, OperationKind::Update, context);
    }

    pub fn download_rollback(&mut self, context: egui::Context) {
        self.silent_check = false;
        let Status::RollbackAvailable(release) = std::mem::replace(&mut self.status, Status::Idle) else {
            return;
        };
        self.start_download(release, OperationKind::Rollback, context);
    }

    fn start_download(&mut self, release: Release, op: OperationKind, context: egui::Context) {
        self.active_op = op;
        self.target_version = Some(release.version.clone());
        let bytes_read = Arc::new(AtomicU64::new(0));
        self.status = Status::Downloading(bytes_read.clone(), release.size);
        let (tx, rx) = mpsc::channel();
        self.receiver = Some(rx);
        let is_rollback = op == OperationKind::Rollback;
        std::thread::spawn(move || {
            crate::set_background_thread_priority(true);
            let _ = tx.send(Event::Prepared(prepare(&release, &bytes_read, is_rollback)));
            context.request_repaint();
        });
    }

    /// Returns true once the helper has started and is waiting for the GUI to exit.
    pub fn poll(&mut self, before_install: impl FnOnce(OperationKind) -> Result<(), String>) -> bool {
        let Some(rx) = &self.receiver else {
            return false;
        };
        let event = match rx.try_recv() {
            Ok(event) => event,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => {
                let silent = std::mem::take(&mut self.silent_check);
                self.receiver = None;
                if matches!(self.status, Status::Checking | Status::CheckingRollback) {
                    self.target_version = None;
                }
                self.status = if silent {
                    Status::Idle
                } else if self.active_op == OperationKind::Rollback {
                    Status::Error("Поток отката завершился раньше времени.".into())
                } else {
                    Status::Error("Поток обновления завершился раньше времени.".into())
                };
                return false;
            }
        };
        let silent = std::mem::take(&mut self.silent_check);
        self.receiver = None;
        self.status = match event {
            Event::Checked(Ok(Check::NoRelease)) => {
                self.target_version = None;
                if silent { Status::Idle } else { Status::NoRelease }
            }
            Event::Checked(Ok(Check::Current)) => {
                self.target_version = None;
                if silent { Status::Idle } else { Status::Current }
            }
            Event::Checked(Ok(Check::Available(release))) => {
                self.target_version = Some(release.version.clone());
                Status::Available(release)
            }
            Event::Checked(Ok(Check::NoPreviousRelease)) => {
                self.target_version = None;
                Status::NoPreviousRelease
            }
            Event::Checked(Ok(Check::RollbackAvailable(release))) => {
                self.target_version = Some(release.version.clone());
                Status::RollbackAvailable(release)
            }
            Event::Checked(Err(error)) => {
                self.target_version = None;
                if silent {
                    crate::log_step(&format!("AUTO-UPDATE CHECK: {error}"));
                    Status::Idle
                } else {
                    Status::Error(error)
                }
            }
            Event::Prepared(Err(error)) => Status::Error(error),
            Event::Prepared(Ok(stage)) => match before_install(self.active_op).and_then(|()| {
                #[cfg(test)]
                if self.test_skip_helper_spawn {
                    return Ok(());
                }
                start_helper(stage)
            }) {
                Ok(()) => {
                    self.status = Status::Restarting;
                    return true;
                }
                Err(error) => Status::Error(error),
            },
        };
        false
    }
}

/// Returns the `dismissed_update_version` to persist before rolling back from `current`,
/// or `None` if `existing` already suppresses `current` or a newer release.
pub fn rollback_dismissed_version(existing: &str, current: &str) -> Option<String> {
    let cur_clean = current.trim().trim_start_matches(['v', 'V']);
    let ext_clean = existing.trim().trim_start_matches(['v', 'V']);
    if let (Ok(ext_v), Ok(cur_v)) = (Version::parse(ext_clean), Version::parse(cur_clean)) {
        if ext_v >= cur_v {
            return None;
        }
    } else if !ext_clean.is_empty() && ext_clean == cur_clean {
        return None;
    }
    Some(cur_clean.to_owned())
}

#[cfg(test)]
pub fn test_release(version: &str, notes: &str, size: u64) -> Release {
    Release {
        version: Version::parse(version).expect("valid test semver"),
        notes: notes.to_owned(),
        size,
        url: format!("{REPO}/releases/download/v{version}/{ASSET}"),
        digest: "0".repeat(64),
    }
}

fn client(timeout: Duration) -> Result<ureq::Agent, String> {
    let tls = native_tls::TlsConnector::new().map_err(|err| err.to_string())?;
    Ok(ureq::AgentBuilder::new()
        .tls_connector(Arc::new(tls))
        .user_agent(&format!("DBDOverlaySuite/{VERSION}"))
        .timeout(timeout)
        .build())
}

fn download_client() -> Result<ureq::Agent, String> {
    let tls = native_tls::TlsConnector::new().map_err(|err| err.to_string())?;
    Ok(ureq::AgentBuilder::new()
        .tls_connector(Arc::new(tls))
        .user_agent(&format!("DBDOverlaySuite/{VERSION}"))
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(30))
        .build())
}

fn check_release() -> Result<Check, String> {
    let response = client(Duration::from_secs(15))?
        .get(LATEST)
        .set("Accept", "application/vnd.github+json")
        .call();
    let response = match response {
        Ok(response) => response,
        Err(ureq::Error::Status(404, _)) => return Ok(Check::NoRelease),
        Err(error) => return Err(format!("Не удалось проверить релизы GitHub ({error}).")),
    };
    let mut data = Vec::new();
    response
        .into_reader()
        .take(1024 * 1024 + 1)
        .read_to_end(&mut data)
        .map_err(|err| err.to_string())?;
    if data.len() > 1024 * 1024 {
        return Err("Ответ GitHub превышает допустимый размер.".into());
    }
    let release =
        serde_json::from_slice(&data).map_err(|err| format!("Неверный ответ GitHub ({err})."))?;
    let candidate = parse_release(
        release,
        &Version::parse(VERSION).expect("Cargo package version"),
    )?;
    Ok(candidate.map_or(Check::Current, Check::Available))
}

fn check_previous_release() -> Result<Check, String> {
    let agent = client(Duration::from_secs(15))?;
    let current = Version::parse(VERSION).expect("Cargo package version");
    let candidate = find_previous_release_paginated(
        &current,
        RELEASES_PER_PAGE,
        MAX_RELEASE_PAGES,
        |page| {
            let url = format!("{RELEASES}?per_page={RELEASES_PER_PAGE}&page={page}");
            let response = match agent
                .get(&url)
                .set("Accept", "application/vnd.github+json")
                .call()
            {
                Ok(response) => response,
                Err(ureq::Error::Status(404, _)) => return Ok(None),
                Err(error) => {
                    return Err(format!("Не удалось проверить релизы GitHub ({error})."));
                }
            };
            let mut data = Vec::new();
            response
                .into_reader()
                .take(MAX_RELEASES_JSON as u64 + 1)
                .read_to_end(&mut data)
                .map_err(|err| err.to_string())?;
            if data.len() > MAX_RELEASES_JSON {
                return Err("Ответ GitHub превышает допустимый размер.".into());
            }
            let releases: Vec<GitHubRelease> = serde_json::from_slice(&data)
                .map_err(|err| format!("Неверный ответ GitHub ({err})."))?;
            Ok(Some(releases))
        },
    )?;
    Ok(candidate.map_or(Check::NoPreviousRelease, Check::RollbackAvailable))
}

fn build_release(release: GitHubRelease, version: Version) -> Result<Release, String> {
    let tag = &release.tag_name;
    if !version.build.is_empty() {
        return Err("Используйте обычный номер версии без суффикса сборки.".into());
    }
    let asset = release
        .assets
        .into_iter()
        .find(|asset| asset.name == ASSET && asset.state == "uploaded")
        .ok_or_else(|| format!("В релизе {tag} нет файла {ASSET}."))?;
    let digest = asset
        .digest
        .as_deref()
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .filter(|digest| digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("GitHub не опубликовал SHA-256 для архива.")?
        .to_ascii_lowercase();
    if asset.size == 0 || asset.size > MAX_ZIP {
        return Err("Размер архива обновления недопустим.".into());
    }
    Ok(Release {
        version,
        // Keep enough raw characters for full bilingual RU+EN release notes before UI language filtering.
        notes: release
            .body
            .unwrap_or_default()
            .chars()
            .take(8192)
            .collect(),
        size: asset.size,
        url: format!("{REPO}/releases/download/{tag}/{ASSET}"),
        digest,
    })
}

fn parse_release(release: GitHubRelease, current: &Version) -> Result<Option<Release>, String> {
    let tag = &release.tag_name;
    let version = Version::parse(tag.strip_prefix(['v', 'V']).unwrap_or(tag)).map_err(|_| {
        "Тег релиза GitHub должен содержать номер версии, например v4.1.0.".to_owned()
    })?;
    if release.draft || release.prerelease || !version.pre.is_empty() || &version <= current {
        return Ok(None);
    }
    build_release(release, version).map(Some)
}

fn accumulate_previous_releases(
    releases: Vec<GitHubRelease>,
    current: &Version,
    best: &mut Option<Release>,
    saw_invalid_candidate: &mut bool,
) {
    // Portable updater protocol (`portable-version.txt` + `--updated` readiness handshake) starts at v4.6.0.
    let min_compatible = Version::new(4, 6, 0);
    for release in releases {
        if release.draft || release.prerelease {
            continue;
        }
        let tag = release.tag_name.as_str();
        let Ok(version) = Version::parse(tag.strip_prefix(['v', 'V']).unwrap_or(tag)) else {
            continue;
        };
        if !version.pre.is_empty()
            || !version.build.is_empty()
            || &version >= current
            || version < min_compatible
        {
            continue;
        }
        match build_release(release, version) {
            Ok(candidate) => {
                if best
                    .as_ref()
                    .is_none_or(|prev| candidate.version > prev.version)
                {
                    *best = Some(candidate);
                }
            }
            Err(_) => {
                *saw_invalid_candidate = true;
            }
        }
    }
}

fn finalize_previous_release(
    best: Option<Release>,
    saw_invalid_candidate: bool,
) -> Result<Option<Release>, String> {
    if best.is_some() {
        Ok(best)
    } else if saw_invalid_candidate {
        Err("Предыдущая версия на GitHub не содержит подходящий Portable-архив или SHA-256.".into())
    } else {
        Ok(None)
    }
}

fn find_previous_release_paginated<F>(
    current: &Version,
    per_page: usize,
    max_pages: usize,
    mut fetch_page: F,
) -> Result<Option<Release>, String>
where
    F: FnMut(usize) -> Result<Option<Vec<GitHubRelease>>, String>,
{
    let mut best: Option<Release> = None;
    let mut saw_invalid_candidate = false;
    for page in 1..=max_pages {
        let Some(releases) = fetch_page(page)? else {
            break;
        };
        let count = releases.len();
        accumulate_previous_releases(releases, current, &mut best, &mut saw_invalid_candidate);
        if count < per_page {
            break;
        }
    }
    finalize_previous_release(best, saw_invalid_candidate)
}

#[cfg(test)]
fn parse_previous_release(
    releases: Vec<GitHubRelease>,
    current: &Version,
) -> Result<Option<Release>, String> {
    let mut best = None;
    let mut saw_invalid = false;
    accumulate_previous_releases(releases, current, &mut best, &mut saw_invalid);
    finalize_previous_release(best, saw_invalid)
}

struct Sha256Hasher(BCRYPT_HASH_HANDLE);

impl Sha256Hasher {
    fn new() -> Result<Self, String> {
        let mut h = BCRYPT_HASH_HANDLE::default();
        let status = unsafe { BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut h, None, None, 0) };
        if status.is_err() {
            return Err("Не удалось инициализировать SHA-256.".into());
        }
        Ok(Self(h))
    }

    fn update(&mut self, data: &[u8]) -> Result<(), String> {
        if data.is_empty() {
            return Ok(());
        }
        let status = unsafe { BCryptHashData(self.0, data, 0) };
        if status.is_err() {
            return Err("Ошибка расчёта SHA-256.".into());
        }
        Ok(())
    }

    fn finish(mut self) -> Result<[u8; 32], String> {
        let mut digest = [0u8; 32];
        let status = unsafe { BCryptFinishHash(self.0, &mut digest, 0) };
        let _ = unsafe { BCryptDestroyHash(self.0) };
        self.0 = BCRYPT_HASH_HANDLE::default();
        if status.is_err() {
            return Err("Ошибка завершения SHA-256.".into());
        }
        Ok(digest)
    }
}

impl Drop for Sha256Hasher {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            let _ = unsafe { BCryptDestroyHash(self.0) };
        }
    }
}

fn download_to_file(
    release: &Release,
    dest: &Path,
    progress: &AtomicU64,
    is_rollback: bool,
) -> Result<(), String> {
    let dl_err = |err: ureq::Error| {
        if is_rollback {
            format!("Не удалось скачать предыдущую версию ({err}).")
        } else {
            format!("Не удалось скачать обновление ({err}).")
        }
    };
    let agent = download_client()?;
    let response = match agent.get(&release.url).call() {
        Ok(resp) => resp,
        Err(ureq::Error::Transport(_)) | Err(ureq::Error::Status(500..=599, _)) => {
            std::thread::sleep(Duration::from_millis(800));
            agent.get(&release.url).call().map_err(dl_err)?
        }
        Err(err) => return Err(dl_err(err)),
    };
    let mut reader = response.into_reader().take(release.size + 1);
    let mut file = io::BufWriter::with_capacity(
        64 * 1024,
        fs::File::create(dest).map_err(|err| err.to_string())?,
    );
    let mut hasher = Sha256Hasher::new()?;
    let mut chunk = [0u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let n = reader
            .read(&mut chunk)
            .map_err(|err| format!("Загрузка прервалась ({err})."))?;
        if n == 0 {
            break;
        }
        let slice = &chunk[..n];
        hasher.update(slice)?;
        file.write_all(slice).map_err(|err| err.to_string())?;
        total = total.saturating_add(n as u64);
        progress.store(total, Ordering::Relaxed);
    }
    file.flush().map_err(|err| err.to_string())?;
    drop(file);
    let digest = hasher.finish()?;
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    if total != release.size || hex != release.digest {
        let _ = fs::remove_file(dest);
        return Err("Архив не прошёл проверку размера или SHA-256. Установка отменена.".into());
    }
    Ok(())
}

#[cfg(test)]
fn verify_digest(data: &[u8], expected: &str) -> bool {
    let Ok(mut hasher) = Sha256Hasher::new() else {
        return false;
    };
    for chunk in data.chunks(3) {
        if hasher.update(chunk).is_err() {
            return false;
        }
    }
    let Ok(digest) = hasher.finish() else {
        return false;
    };
    digest.iter().map(|b| format!("{b:02x}")).collect::<String>() == expected
}

fn prepare(release: &Release, progress: &AtomicU64, is_rollback: bool) -> Result<tempfile::TempDir, String> {
    let exe = std::env::current_exe().map_err(|err| err.to_string())?;
    let root = portable_root(&exe)?;
    let stage = tempfile::Builder::new()
        .prefix(STAGE_PREFIX)
        .tempdir_in(root)
        .map_err(|err| {
            format!("Не удалось создать папку обновления рядом с приложением ({err}).")
        })?;
    let archive = stage.path().join(ASSET);
    download_to_file(release, &archive, progress, is_rollback)?;
    let incoming = stage.path().join("incoming");
    fs::create_dir(&incoming).map_err(|err| err.to_string())?;
    unpack(&archive, &incoming)?;
    validate_bundle(&incoming, &release.version.to_string())?;
    fs::remove_file(&archive).map_err(|err| err.to_string())?;
    fs::copy(exe, stage.path().join(HELPER)).map_err(|err| err.to_string())?;
    if is_rollback {
        create_marker(
            &stage.path().join(ROLLBACK_MARKER),
            release.version.to_string().as_bytes(),
        )
        .map_err(|err| err.to_string())?;
    }
    Ok(stage)
}

fn portable_root(exe: &Path) -> Result<&Path, String> {
    let root = exe.parent().ok_or("Не найдена папка приложения.")?;
    if exe.file_name().and_then(|s| s.to_str()) != Some(EXE)
        || root.join("Cargo.toml").is_file()
        || !root.join("assets").is_dir()
        || !fs::read_to_string(root.join(VERSION_FILE)).is_ok_and(|marker| marker.trim() == VERSION)
    {
        return Err("Запустите DBDOverlaySuite.exe из распакованной папки Portable.".into());
    }
    Ok(root)
}

fn unpack(archive: &Path, incoming: &Path) -> Result<(), String> {
    let powershell =
        PathBuf::from(std::env::var_os("SystemRoot").ok_or("Не найдена папка Windows.")?)
            .join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let mut child = Command::new(powershell)
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            include_str!("unpack_update.ps1"),
        ])
        .env("DBD_UPDATE_ARCHIVE", archive)
        .env("DBD_UPDATE_INCOMING", incoming)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .spawn()
        .map_err(|err| format!("Не удалось запустить распаковку обновления ({err})."))?;
    let stderr_handle = child.stderr.take().map(|pipe| {
        std::thread::spawn(move || {
            crate::set_background_thread_priority(true);
            let mut buf = Vec::new();
            let _ = pipe.take(16 * 1024).read_to_end(&mut buf);
            buf
        })
    });
    let deadline = Instant::now() + Duration::from_secs(120);
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Распаковка обновления превысила время ожидания.".into());
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("Не удалось дождаться распаковки обновления ({err})."));
            }
        }
    };
    let stderr_bytes = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    if !status.success() {
        crate::log_step(&format!(
            "UPDATE ZIP: {}",
            String::from_utf8_lossy(&stderr_bytes).trim()
        ));
        return Err("ZIP обновления не удалось распаковать. Проверьте архив в релизе.".into());
    }
    Ok(())
}

fn validate_bundle(incoming: &Path, version: &str) -> Result<(), String> {
    let marker = fs::read_to_string(incoming.join(VERSION_FILE))
        .map_err(|_| "В архиве отсутствует номер сборки.")?;
    if marker.trim() != version
        || !incoming.join("assets/data/images.json").is_file()
        || !incoming.join("README.md").is_file()
        || !incoming.join("run-admin.bat").is_file()
    {
        return Err("Версия или состав Portable-архива не совпадают с релизом.".into());
    }
    let mut header = [0; 2];
    fs::File::open(incoming.join(EXE))
        .and_then(|mut file| file.read_exact(&mut header))
        .map_err(|_| "В архиве отсутствует EXE.")?;
    if &header != b"MZ" {
        return Err("Некорректный EXE в архиве обновления.".into());
    }
    Ok(())
}

fn start_helper(stage: tempfile::TempDir) -> Result<(), String> {
    Command::new(stage.path().join(HELPER))
        .args(["--apply-portable-update", &std::process::id().to_string()])
        .current_dir(stage.path())
        .spawn()
        .map_err(|err| format!("Не удалось запустить установщик ({err})."))?;
    let _ = stage.keep();
    Ok(())
}

fn stage_near(root: &Path, stage: &Path) -> bool {
    stage
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with(STAGE_PREFIX))
        && stage.parent() == Some(root)
        && fs::symlink_metadata(stage)
            .is_ok_and(|meta| meta.is_dir() && meta.file_attributes() & 0x400 == 0)
}

struct Install<'a> {
    root: &'a Path,
    incoming: PathBuf,
    backup: PathBuf,
    touched: Vec<(&'static str, bool, bool)>,
    replaced_exe: bool,
}

#[derive(Serialize, Deserialize)]
struct Transaction {
    previous: [bool; 4],
}

fn create_marker(path: &Path, contents: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("missing marker directory"))?;
    let mut marker = tempfile::NamedTempFile::new_in(parent)?;
    marker.write_all(contents)?;
    marker.as_file().sync_all()?;
    replace_file(marker.path(), path)
}

fn restore_before_exe_swap(root: &Path, stage: &Path) -> io::Result<bool> {
    let incoming = stage.join("incoming");
    let backup = stage.join("backup");
    // The executable is swapped last, in a single same-volume operation.
    // If it already moved, all new resources are installed. Keep that backup
    // available if the normal health check could not finish.
    if !incoming.join(EXE).is_file() || stage.join("finished").is_file() {
        return Ok(false);
    }
    for dir in [&incoming, &backup] {
        if !fs::symlink_metadata(dir)
            .is_ok_and(|meta| meta.is_dir() && meta.file_attributes() & 0x400 == 0)
        {
            return Err(io::Error::other("unexpected update staging directory"));
        }
    }
    let transaction: Transaction =
        serde_json::from_slice(&fs::read(stage.join(TRANSACTION))?).map_err(io::Error::other)?;
    for (&name, was_present) in MANAGED.iter().zip(transaction.previous).rev() {
        let target = root.join(name);
        let previous = backup.join(name);
        let candidate = incoming.join(name);
        if previous.exists() || !was_present {
            if target.exists() && !candidate.exists() {
                rename_with_retry(&target, &candidate)?;
            }
            if previous.exists() {
                rename_with_retry(&previous, &target)?;
            }
        }
    }
    create_marker(&stage.join("finished"), b"recovered")?;
    Ok(true)
}

/// Recover a partially moved resource set before loading assets on regular startup,
/// and remove orphaned staging directories left behind by aborted/completed updates.
pub fn recover_interrupted(root: &Path) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let stage = entry.path();
        if !stage_near(root, &stage) {
            continue;
        }
        if stage.join(TRANSACTION).is_file() {
            match restore_before_exe_swap(root, &stage) {
                Ok(true) => {
                    crate::log_step("UPDATE: interrupted resource moves restored");
                    let _ = fs::remove_dir_all(&stage);
                }
                Ok(false) => {
                    if stage.join("finished").is_file() {
                        let _ = fs::remove_dir_all(&stage);
                    }
                }
                Err(err) => crate::log_step(&format!("UPDATE recovery at {}: {err}", stage.display())),
            }
        } else {
            // No transaction yet (aborted mid-download/unpack) or already finished: prune if stale (>5 min).
            let stale = fs::metadata(&stage)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| now.duration_since(t).ok())
                .is_some_and(|age| age > Duration::from_secs(300));
            if stage.join("finished").is_file() || stale {
                let _ = fs::remove_dir_all(&stage);
            }
        }
    }
}

impl<'a> Install<'a> {
    fn new(root: &'a Path, stage: &Path) -> Self {
        Self {
            root,
            incoming: stage.join("incoming"),
            backup: stage.join("backup"),
            touched: Vec::new(),
            replaced_exe: false,
        }
    }

    fn commit(&mut self) -> io::Result<()> {
        for name in MANAGED.iter().copied().chain([EXE]) {
            if fs::symlink_metadata(self.root.join(name))
                .is_ok_and(|meta| meta.file_attributes() & 0x400 != 0)
            {
                return Err(io::Error::other(format!(
                    "Ссылка в папке установки: {name}"
                )));
            }
        }
        fs::create_dir(&self.backup)?;
        fs::copy(self.root.join(EXE), self.backup.join(EXE))?;
        let previous = std::array::from_fn(|index| self.root.join(MANAGED[index]).exists());
        let journal = serde_json::to_vec(&Transaction { previous }).map_err(io::Error::other)?;
        let stage = self
            .backup
            .parent()
            .ok_or_else(|| io::Error::other("missing update directory"))?;
        create_marker(&stage.join(TRANSACTION), &journal)?;
        for &name in MANAGED {
            let installed = self.root.join(name);
            let had_previous = installed.exists();
            if had_previous {
                rename_with_retry(&installed, &self.backup.join(name))?;
            }
            self.touched.push((name, had_previous, false));
            rename_with_retry(&self.incoming.join(name), &installed)?;
            self.touched.last_mut().unwrap().2 = true;
        }
        replace_file(&self.incoming.join(EXE), &self.root.join(EXE))?;
        self.replaced_exe = true;
        Ok(())
    }

    fn rollback(&mut self) -> Result<(), String> {
        let mut failures = Vec::new();
        if self.replaced_exe {
            if let Err(err) = replace_file(&self.backup.join(EXE), &self.root.join(EXE)) {
                failures.push(format!("{EXE}: {err}"));
            }
        }
        for (name, had_previous, installed) in self.touched.drain(..).rev() {
            let target = self.root.join(name);
            if installed {
                if let Err(err) = rename_with_retry(&target, &self.incoming.join(name)) {
                    failures.push(format!("{name}: {err}"));
                    continue;
                }
            }
            if had_previous {
                if let Err(err) = rename_with_retry(&self.backup.join(name), &target) {
                    failures.push(format!("{name}: {err}"));
                }
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(failures.join(", "))
        }
    }
}

fn is_transient_win_lock(err: &io::Error) -> bool {
    matches!(err.raw_os_error(), Some(5 | 32 | 33))
        || err.kind() == io::ErrorKind::PermissionDenied
}

fn retry_fs_op<F: FnMut() -> io::Result<()>>(mut op: F) -> io::Result<()> {
    let mut last_err = None;
    for attempt in 0..15u32 {
        match op() {
            Ok(()) => return Ok(()),
            Err(err) if is_transient_win_lock(&err) && attempt < 14 => {
                last_err = Some(err);
                let delay = Duration::from_millis(50 + u64::from(attempt.min(5)) * 20);
                std::thread::sleep(delay);
            }
            Err(err) => return Err(err),
        }
    }
    Err(last_err.unwrap_or_else(|| io::Error::other("file operation failed")))
}

fn rename_with_retry(source: &Path, destination: &Path) -> io::Result<()> {
    retry_fs_op(|| fs::rename(source, destination))
}

fn replace_file(source: &Path, destination: &Path) -> io::Result<()> {
    let wide = |path: &Path| -> Vec<u16> { path.as_os_str().encode_wide().chain([0]).collect() };
    let (source, destination) = (wide(source), wide(destination));
    retry_fs_op(|| {
        unsafe {
            MoveFileExW(
                PCWSTR(source.as_ptr()),
                PCWSTR(destination.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        }
        .map_err(|err| {
            let code = (err.code().0 as u32) & 0xFFFF;
            if matches!(code, 5 | 32 | 33) {
                io::Error::from_raw_os_error(code as i32)
            } else {
                io::Error::other(err.to_string())
            }
        })
    })
}

fn wait_parent(pid: u32) -> Result<(), String> {
    let handle = match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) } {
        Ok(handle) => handle,
        Err(err) if err.code() == windows::core::HRESULT::from_win32(ERROR_INVALID_PARAMETER.0) => {
            return Ok(())
        }
        Err(err) => return Err(format!("Не удалось дождаться закрытия оверлея ({err}).")),
    };
    let waited = unsafe { WaitForSingleObject(handle, 45_000) };
    let _ = unsafe { CloseHandle(handle) };
    if waited != WAIT_OBJECT_0 {
        return Err("Оверлей не закрылся вовремя. Файлы не заменены.".into());
    }
    Ok(())
}

fn launch(root: &Path, mode: &str, stage: &Path) -> io::Result<Child> {
    Command::new(root.join(EXE))
        .arg(mode)
        .arg(stage)
        .current_dir(root)
        .spawn()
}

fn wait_ready(child: &mut Child, stage: &Path, is_rollback: bool) -> Result<(), String> {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(status) = child.try_wait().map_err(|err| err.to_string())? {
            return Err(if is_rollback {
                format!("Предыдущая версия завершилась при запуске ({status}).")
            } else {
                format!("Новая версия завершилась при запуске ({status}).")
            });
        }
        if stage.join("ready").is_file() {
            return Ok(());
        }
        if Instant::now() >= until {
            return Err(if is_rollback {
                "Предыдущая версия не завершила запуск вовремя.".into()
            } else {
                "Новая версия не завершила запуск вовремя.".into()
            });
        }
        std::thread::sleep(Duration::from_millis(120));
    }
}

pub fn maybe_run_helper() -> bool {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new("--apply-portable-update")) {
        return false;
    }
    if let Err(err) = apply_from_helper(args.next().and_then(|pid| pid.to_str()?.parse().ok())) {
        crate::log_step(&format!("UPDATE: {err}"));
        let is_rollback = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|d| d.join(ROLLBACK_MARKER).is_file()))
            .unwrap_or(false);
        let text: Vec<u16> = err.encode_utf16().chain([0]).collect();
        let title_str = if is_rollback {
            "DBD Overlay — откат версии"
        } else {
            "DBD Overlay — обновление"
        };
        let title: Vec<u16> = title_str.encode_utf16().chain([0]).collect();
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
            MessageBoxW(
                None,
                PCWSTR(text.as_ptr()),
                PCWSTR(title.as_ptr()),
                MB_OK | MB_ICONERROR,
            );
        }
    }
    true
}

fn apply_from_helper(pid: Option<u32>) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|err| err.to_string())?;
    let stage = exe.parent().ok_or("Не найдена папка обновления.")?;
    let root = stage.parent().ok_or("Не найдена папка приложения.")?;
    if exe.file_name().and_then(|name| name.to_str()) != Some(HELPER) || !stage_near(root, stage) {
        return Err("Недопустимое расположение установщика.".into());
    }
    let is_rollback = stage.join(ROLLBACK_MARKER).is_file();
    wait_parent(
        pid.filter(|&pid| pid != 0)
            .ok_or("Не указан процесс оверлея.")?,
    )?;
    let mut lock = Some(
        crate::acquire_single_instance_with_wait(Duration::from_secs(3)).ok_or(if is_rollback {
            "Оверлей уже запущен. Повторите откат после его закрытия."
        } else {
            "Оверлей уже запущен. Повторите обновление после его закрытия."
        })?,
    );
    let mut install = Install::new(root, stage);
    let result = install.commit();
    let result = match result {
        Err(err) => Err(format!("Не удалось заменить файлы ({err}).")),
        Ok(()) => {
            drop(lock.take());
            match launch(root, "--updated", stage) {
                Ok(mut child) => {
                    let ready = wait_ready(&mut child, stage, is_rollback);
                    if ready.is_err() {
                        let _ = child.kill();
                        let _ = child.wait();
                    }
                    ready
                }
                Err(err) => Err(if is_rollback {
                    format!("Не удалось открыть предыдущую версию ({err}).")
                } else {
                    format!("Не удалось открыть новую версию ({err}).")
                }),
            }
        }
    };
    if let Err(err) = result {
        let lock = lock
            .or_else(|| crate::acquire_single_instance_with_wait(Duration::from_secs(3)))
            .ok_or_else(|| {
                format!(
                    "{err}\nЗакройте оверлей. Резервная копия сохранена в {}.",
                    install.backup.display()
                )
            })?;
        if let Err(rollback) = install.rollback() {
            return Err(format!(
                "{err}\nВосстановление не завершилось ({rollback}). Резервная копия: {}.",
                install.backup.display()
            ));
        }
        let _ = fs::write(stage.join("issue.txt"), &err);
        drop(lock);
        launch(root, "--update-rolled-back", stage).map_err(|err| {
            if is_rollback {
                format!("Текущая версия восстановлена, но не запустилась ({err}).")
            } else {
                format!("Предыдущая версия восстановлена, но не запустилась ({err}).")
            }
        })?;
    }
    let _ = fs::write(stage.join("finished"), "");
    Ok(())
}

pub struct Startup {
    stage: PathBuf,
    rolled_back: bool,
    is_rollback_install: bool,
}

impl Startup {
    pub fn from_args(root: &Path) -> Option<Self> {
        Self::from_args_iter(root, std::env::args_os().skip(1))
    }

    fn from_args_iter(
        root: &Path,
        args: impl IntoIterator<Item = std::ffi::OsString>,
    ) -> Option<Self> {
        let mut args = args.into_iter();
        let rolled_back = match args.next()?.to_str()? {
            "--updated" => false,
            "--update-rolled-back" => true,
            _ => return None,
        };
        let stage = PathBuf::from(args.next()?);
        if !(stage_near(root, &stage) && stage.join(HELPER).is_file()) {
            return None;
        }
        let is_rollback_install = stage.join(ROLLBACK_MARKER).is_file();
        Some(Self {
            stage,
            rolled_back,
            is_rollback_install,
        })
    }

    pub fn is_rolled_back(&self) -> bool {
        self.rolled_back
    }

    pub fn status(&self) -> Status {
        if self.rolled_back {
            let detail_raw = fs::read_to_string(self.stage.join("issue.txt")).unwrap_or_default();
            let detail = detail_raw.trim();
            let prefix = if self.is_rollback_install {
                "Откат отменён. Текущая версия восстановлена."
            } else {
                "Обновление отменено. Предыдущая версия восстановлена."
            };
            Status::Error(if detail.is_empty() {
                prefix.to_owned()
            } else {
                format!("{prefix} {detail}")
            })
        } else if self.is_rollback_install {
            Status::RolledBack
        } else {
            Status::Installed
        }
    }

    pub fn ready(self) {
        let stage = self.stage;
        if !self.rolled_back {
            let _ = fs::write(stage.join("ready"), "");
        }
        std::thread::spawn(move || {
            crate::set_background_thread_priority(true);
            // Windows may still hold the helper's executable open for a short time.
            let until = Instant::now() + Duration::from_secs(15);
            while Instant::now() < until {
                if stage.join("finished").is_file()
                    && stage.parent().is_some_and(|root| stage_near(root, &stage))
                {
                    let helper = stage.join(HELPER);
                    if (fs::remove_file(&helper).is_ok() || !helper.exists())
                        && fs::remove_dir_all(&stage).is_ok()
                    {
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str) -> GitHubRelease {
        GitHubRelease {
            tag_name: tag.into(),
            draft: false,
            prerelease: false,
            body: Some("Release notes".into()),
            assets: vec![GitHubAsset {
                name: ASSET.into(),
                state: "uploaded".into(),
                size: 123,
                digest: Some(format!("sha256:{}", "a".repeat(64))),
            }],
        }
    }

    #[test]
    fn only_installs_newer_stable_releases_with_the_expected_asset_and_digest() {
        let installed = Version::new(4, 9, 0);
        let newer = parse_release(release("v4.10.0"), &installed)
            .unwrap()
            .unwrap();
        assert_eq!(newer.version, Version::new(4, 10, 0));

        // Bilingual notes >1600 chars must survive parse_release intact so EN notes aren't truncated before lang filter.
        let mut long_rel = release("v4.10.0");
        let long_body = format!(
            "## 🇷🇺 Что нового в v4.10.0\n{}\n---\n## 🇬🇧 What's New in v4.10.0\n- **English marker** — intact.",
            "- **Пункт** — подробное описание изменения в русском блоке.\n".repeat(32)
        );
        assert!(long_body.chars().count() > 2000);
        long_rel.body = Some(long_body);
        let parsed_long = parse_release(long_rel, &installed).unwrap().unwrap();
        assert!(
            parsed_long.notes.contains("English marker"),
            "parse_release must preserve bilingual English notes past 1600 chars"
        );
        assert!(parse_release(release("V4.10.0"), &installed)
            .unwrap()
            .is_some());
        assert_eq!(
            newer.url,
            format!("{REPO}/releases/download/v4.10.0/{ASSET}")
        );
        assert!(parse_release(release("v4.9.0"), &installed)
            .unwrap()
            .is_none());
        assert!(parse_release(release("v4.8.0"), &installed)
            .unwrap()
            .is_none());
        assert!(parse_release(release("v5.0.0-alpha"), &installed)
            .unwrap()
            .is_none());
        assert!(parse_release(release("../foo"), &installed).is_err());

        let mut missing_digest = release("v5.0.0");
        missing_digest.assets[0].digest = None;
        assert!(parse_release(missing_digest, &installed).is_err());
        let mut wrong_asset = release("v5.0.0");
        wrong_asset.assets[0].name = "Source.zip".into();
        assert!(parse_release(wrong_asset, &installed).is_err());
        assert!(verify_digest(
            b"abc",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        ));
        assert!(!verify_digest(
            b"abd",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        ));
    }

    #[test]
    fn only_an_extracted_portable_install_can_prepare_an_update() {
        let root = tempfile::tempdir().unwrap();
        let exe = root.path().join(EXE);
        fs::create_dir(root.path().join("assets")).unwrap();
        assert!(portable_root(&exe).is_err());
        fs::write(root.path().join(VERSION_FILE), VERSION).unwrap();
        assert_eq!(portable_root(&exe).unwrap(), root.path());
        fs::write(root.path().join("Cargo.toml"), b"[package]").unwrap();
        assert!(portable_root(&exe).is_err());
    }

    #[test]
    fn startup_recovers_moves_interrupted_before_the_executable_swap() {
        let root = tempfile::tempdir().unwrap();
        let stage = root.path().join(".dbd-overlay-update-recovery-test");
        let incoming = stage.join("incoming");
        fs::create_dir_all(incoming.join("assets")).unwrap();
        fs::create_dir(root.path().join("assets")).unwrap();
        fs::write(root.path().join("assets/original"), b"old").unwrap();
        fs::write(incoming.join("assets/replacement"), b"new").unwrap();
        fs::write(root.path().join(EXE), b"old").unwrap();
        fs::write(incoming.join(EXE), b"new").unwrap();
        fs::write(incoming.join("README.md"), b"new").unwrap();
        // Missing run-admin.bat fails after moving assets and the newly added README.
        assert!(Install::new(root.path(), &stage).commit().is_err());
        assert!(root.path().join("assets/replacement").exists());
        assert!(restore_before_exe_swap(root.path(), &stage).unwrap());
        assert!(root.path().join("assets/original").exists());
        assert!(!root.path().join("README.md").exists());
        assert_eq!(fs::read(root.path().join(EXE)).unwrap(), b"old");
        assert!(!restore_before_exe_swap(root.path(), &stage).unwrap());
    }

    #[test]
    fn portable_replacement_can_rollback_after_commit_or_partial_failure() {
        for fail_midway in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let stage = root.path().join(".dbd-overlay-update-test");
            let incoming = stage.join("incoming");
            fs::create_dir_all(incoming.join("assets")).unwrap();
            fs::create_dir(root.path().join("assets")).unwrap();
            fs::write(root.path().join("assets/source"), b"old").unwrap();
            fs::write(incoming.join("assets/source"), b"new").unwrap();
            for name in ["README.md", "run-admin.bat", VERSION_FILE, EXE] {
                fs::write(root.path().join(name), b"old").unwrap();
                if !fail_midway || name != "run-admin.bat" {
                    fs::write(incoming.join(name), b"new").unwrap();
                }
            }
            fs::write(root.path().join("my-portrait.png"), b"mine").unwrap();
            let mut install = Install::new(root.path(), &stage);
            assert_eq!(install.commit().is_err(), fail_midway);
            if !fail_midway {
                assert_eq!(fs::read(root.path().join(EXE)).unwrap(), b"new");
            }
            install.rollback().unwrap();
            assert_eq!(fs::read(root.path().join(EXE)).unwrap(), b"old");
            assert_eq!(fs::read(root.path().join("assets/source")).unwrap(), b"old");
            assert_eq!(fs::read(root.path().join("run-admin.bat")).unwrap(), b"old");
            assert_eq!(
                fs::read(root.path().join("my-portrait.png")).unwrap(),
                b"mine"
            );
        }
    }

    #[test]
    fn previous_release_selection_picks_highest_valid_compatible_version_and_skips_invalid() {
        let current = Version::new(4, 9, 4);

        // Unsorted list with newer, current, drafts, prereleases, bad tags, broken assets, and valid older versions.
        let mut draft_493 = release("v4.9.3");
        draft_493.draft = true;
        let mut pre_493 = release("v4.9.3-beta.1");
        pre_493.prerelease = true;
        let mut broken_493 = release("v4.9.3");
        broken_493.assets[0].digest = None;
        let mut unuploaded_493 = release("v4.9.3");
        unuploaded_493.assets[0].state = "starter".into();
        let mut oversized_493 = release("v4.9.3");
        oversized_493.assets[0].size = MAX_ZIP + 1;

        let mut v492 = release("V4.9.2");
        v492.body = Some(format!(
            "## 🇷🇺 Что нового в v4.9.2\n{}\n---\n## 🇬🇧 What's New in v4.9.2\n- **English rollback note** — preserved.",
            "- **Пункт** — подробное описание изменения в русском блоке.\n".repeat(32)
        ));

        let picked = parse_previous_release(
            vec![
                release("v4.9.1"),
                release("v4.9.5"),
                release("v4.9.4"),
                draft_493,
                pre_493,
                release("../evil"),
                release("v4.9.3+build1"),
                broken_493,
                unuploaded_493,
                oversized_493,
                v492,
                release("v4.5.3"),
            ],
            &current,
        )
        .unwrap()
        .expect("should select highest valid older release");
        assert_eq!(picked.version, Version::new(4, 9, 2));
        assert_eq!(picked.url, format!("{REPO}/releases/download/V4.9.2/{ASSET}"));
        assert!(picked.notes.contains("English rollback note"));

        // Picks strictly max semver < current regardless of GitHub array order.
        let picked_order = parse_previous_release(
            vec![release("v4.9.0"), release("v4.9.3"), release("v4.9.2")],
            &current,
        )
        .unwrap()
        .unwrap();
        assert_eq!(picked_order.version, Version::new(4, 9, 3));

        // Enforces minimum compatible protocol version v4.6.0 (v4.5.3 had no portable updater).
        assert!(parse_previous_release(vec![release("v4.6.0"), release("v4.5.3")], &Version::new(4, 6, 0))
            .unwrap()
            .is_none());
        assert_eq!(
            parse_previous_release(vec![release("v4.6.0"), release("v4.5.3")], &Version::new(4, 6, 1))
                .unwrap()
                .unwrap()
                .version,
            Version::new(4, 6, 0)
        );

        // Empty list or only >= current -> Ok(None).
        assert!(parse_previous_release(vec![], &current).unwrap().is_none());
        assert!(parse_previous_release(vec![release("v4.9.4"), release("v4.9.5")], &current)
            .unwrap()
            .is_none());

        // Candidate < current (>= 4.6.0) exists but lacks valid SHA-256 and no fallback exists -> Err.
        let mut missing_sha = release("v4.9.3");
        missing_sha.assets[0].digest = None;
        assert!(parse_previous_release(vec![release("v4.9.4"), missing_sha], &current).is_err());
    }

    #[test]
    fn rollback_startup_status_cancel_and_poll_behavior_match_contract() {
        let root = tempfile::tempdir().unwrap();
        let stage = root.path().join(".dbd-overlay-update-rb-test");
        fs::create_dir(&stage).unwrap();
        fs::write(stage.join(HELPER), b"helper").unwrap();
        create_marker(&stage.join(ROLLBACK_MARKER), b"4.9.3").unwrap();
        fs::write(stage.join("issue.txt"), "crash").unwrap();

        // Successful rollback launch (`--updated` + rollback marker) -> Status::RolledBack, is_rolled_back() == false.
        let ok_startup = Startup {
            stage: stage.clone(),
            rolled_back: false,
            is_rollback_install: true,
        };
        assert!(!ok_startup.is_rolled_back());
        assert!(matches!(ok_startup.status(), Status::RolledBack));
        let u_ok = Updater::new(ok_startup.status());
        assert!(u_ok.is_rollback());

        // Failed rollback auto-reverted (`--update-rolled-back` + rollback marker) -> clear rollback error.
        let err_startup = Startup {
            stage: stage.clone(),
            rolled_back: true,
            is_rollback_install: true,
        };
        assert!(err_startup.is_rolled_back());
        let st = err_startup.status();
        match &st {
            Status::Error(msg) => {
                assert!(msg.starts_with("Откат отменён. Текущая версия восстановлена."));
                assert!(msg.contains("crash"));
            }
            _ => panic!("expected Status::Error for failed rollback"),
        }
        assert!(Updater::new(st).is_rollback());

        // Forward update failure keeps the existing forward-update error copy untouched.
        let fwd_err = Startup {
            stage: stage.clone(),
            rolled_back: true,
            is_rollback_install: false,
        };
        match fwd_err.status() {
            Status::Error(msg) => assert!(msg.starts_with("Обновление отменено. Предыдущая версия восстановлена.")),
            _ => panic!("expected Status::Error for failed update"),
        }

        // cancel_rollback resets RollbackAvailable -> Idle, but never touches Available.
        let mut rb_updater = Updater::new(Status::RollbackAvailable(test_release("4.9.3", "", 1024)));
        assert!(rb_updater.is_rollback());
        rb_updater.cancel_rollback();
        assert!(matches!(rb_updater.status, Status::Idle));
        assert!(!rb_updater.is_rollback());

        let mut fwd_updater = Updater::new(Status::Available(test_release("4.9.5", "", 1024)));
        fwd_updater.cancel_rollback();
        assert!(matches!(fwd_updater.status, Status::Available(_)));

        // poll passes OperationKind::Rollback to before_install and surfaces errors without spawning helper.
        let (tx, rx) = mpsc::channel();
        let stage_td = tempfile::Builder::new().prefix(STAGE_PREFIX).tempdir_in(root.path()).unwrap();
        tx.send(Event::Prepared(Ok(stage_td))).unwrap();
        let mut poll_updater = Updater {
            status: Status::Downloading(Arc::new(AtomicU64::new(10)), 10),
            receiver: Some(rx),
            silent_check: false,
            active_op: OperationKind::Rollback,
            target_version: Some(Version::new(4, 9, 3)),
            test_skip_helper_spawn: false,
        };
        let mut seen_op = None;
        let exiting = poll_updater.poll(|op| {
            seen_op = Some(op);
            Err("Откат отложен до сохранения настроек (disk full).".into())
        });
        assert!(!exiting);
        assert_eq!(seen_op, Some(OperationKind::Rollback));
        assert!(matches!(poll_updater.status, Status::Error(ref m) if m.contains("disk full")));
    }

    #[test]
    fn rollback_dismissed_version_preserves_newer_dismissals_and_sets_current() {
        assert_eq!(rollback_dismissed_version("", "4.9.4"), Some("4.9.4".into()));
        assert_eq!(rollback_dismissed_version("4.9.3", "4.9.4"), Some("4.9.4".into()));
        assert_eq!(rollback_dismissed_version("v4.9.4", "4.9.4"), None);
        assert_eq!(rollback_dismissed_version("4.9.4", "4.9.4"), None);
        assert_eq!(
            rollback_dismissed_version("4.9.5", "4.9.4"),
            None,
            "rolling back from 4.9.4 must not clobber a previously dismissed newer release 4.9.5"
        );
        assert_eq!(rollback_dismissed_version("v5.0.0", "4.9.4"), None);
        assert_eq!(rollback_dismissed_version("not-a-semver", "4.9.4"), Some("4.9.4".into()));
    }

    #[test]
    fn startup_from_args_validates_stage_near_and_handles_empty_issue() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let outside_stage = outside.path().join(".dbd-overlay-update-evil");
        fs::create_dir(&outside_stage).unwrap();
        fs::write(outside_stage.join(HELPER), b"helper").unwrap();
        create_marker(&outside_stage.join(ROLLBACK_MARKER), b"4.9.3").unwrap();

        // Untrusted stage outside `root` must be rejected cleanly.
        assert!(Startup::from_args_iter(
            root.path(),
            ["--updated".into(), outside_stage.as_os_str().to_os_string()],
        )
        .is_none());

        // Valid stage inside `root` without helper must also be rejected.
        let stage = root.path().join(".dbd-overlay-update-valid");
        fs::create_dir(&stage).unwrap();
        create_marker(&stage.join(ROLLBACK_MARKER), b"4.9.3").unwrap();
        assert!(Startup::from_args_iter(
            root.path(),
            ["--updated".into(), stage.as_os_str().to_os_string()],
        )
        .is_none());

        // Adding helper allows detection; empty issue.txt yields clean error with no trailing space.
        fs::write(stage.join(HELPER), b"helper").unwrap();
        let ok_st = Startup::from_args_iter(
            root.path(),
            ["--updated".into(), stage.as_os_str().to_os_string()],
        )
        .expect("valid rollback startup");
        assert!(!ok_st.is_rolled_back());
        assert!(matches!(ok_st.status(), Status::RolledBack));

        let err_st = Startup::from_args_iter(
            root.path(),
            ["--update-rolled-back".into(), stage.as_os_str().to_os_string()],
        )
        .expect("valid reverted rollback startup");
        assert!(err_st.is_rolled_back());
        match err_st.status() {
            Status::Error(msg) => assert_eq!(msg, "Откат отменён. Текущая версия восстановлена."),
            _ => panic!("expected Status::Error"),
        }
    }

    #[test]
    fn updater_check_guards_while_downloading_and_disconnect_uses_op_message() {
        let ctx = egui::Context::default();
        let mut u = Updater {
            status: Status::Downloading(Arc::new(AtomicU64::new(0)), 100),
            receiver: None,
            silent_check: false,
            active_op: OperationKind::Rollback,
            target_version: Some(Version::new(4, 9, 3)),
            test_skip_helper_spawn: false,
        };
        u.check(ctx.clone());
        assert!(matches!(u.status, Status::Downloading(..)));
        assert!(u.is_rollback());
        u.check_rollback(ctx);
        assert!(matches!(u.status, Status::Downloading(..)));

        // Disconnected rollback worker reports rollback-specific error.
        let (tx, rx) = mpsc::channel::<Event>();
        drop(tx);
        u.receiver = Some(rx);
        assert!(!u.poll(|_| Ok(())));
        match &u.status {
            Status::Error(msg) => assert_eq!(msg, "Поток отката завершился раньше времени."),
            _ => panic!("expected rollback disconnect error"),
        }
    }

    #[test]
    fn portable_rollback_zip_unpack_validate_commit_and_revert_end_to_end() {
        let root = tempfile::tempdir().unwrap();
        // Seed a mock installed v4.9.4 Portable folder plus user-owned custom file.
        fs::create_dir_all(root.path().join("assets/data")).unwrap();
        fs::write(root.path().join("assets/data/images.json"), b"{\"v\":\"4.9.4\"}").unwrap();
        fs::write(root.path().join("README.md"), b"readme 4.9.4").unwrap();
        fs::write(root.path().join("run-admin.bat"), b"@echo 4.9.4").unwrap();
        fs::write(root.path().join(VERSION_FILE), b"4.9.4").unwrap();
        fs::write(root.path().join(EXE), b"MZ-4.9.4").unwrap();
        fs::write(root.path().join("custom-user.txt"), b"keep-me").unwrap();

        // Build a real DBDOverlaySuite-Portable.zip for target previous release 4.9.3.
        let stage = root.path().join(".dbd-overlay-update-e2e-rb");
        let incoming = stage.join("incoming");
        fs::create_dir_all(&incoming).unwrap();
        let zip_path = stage.join(ASSET);
        let ps = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join("System32/WindowsPowerShell/v1.0/powershell.exe");
        let zip_script = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression.FileSystem
$z = [IO.Compression.ZipFile]::Open($env:DBD_TEST_ZIP, 'Create')
try {
    $entries = @{
        'DBDOverlaySuite-Portable/DBDOverlaySuite.exe' = 'MZ-4.9.3'
        'DBDOverlaySuite-Portable/README.md' = 'readme 4.9.3'
        'DBDOverlaySuite-Portable/run-admin.bat' = '@echo 4.9.3'
        'DBDOverlaySuite-Portable/portable-version.txt' = '4.9.3'
        'DBDOverlaySuite-Portable/assets/data/images.json' = '{"v":"4.9.3"}'
    }
    foreach ($kv in $entries.GetEnumerator()) {
        $s = $z.CreateEntry($kv.Key).Open()
        try {
            $b = [Text.Encoding]::UTF8.GetBytes($kv.Value)
            $s.Write($b, 0, $b.Length)
        } finally { $s.Dispose() }
    }
} finally { $z.Dispose() }
"#;
        let st = Command::new(ps)
            .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", zip_script])
            .env("DBD_TEST_ZIP", &zip_path)
            .status()
            .unwrap();
        assert!(st.success(), "creating test portable ZIP failed");

        // Run the real updater unpack + validate_bundle + rollback marker + transactional Install::commit!
        unpack(&zip_path, &incoming).unwrap();
        validate_bundle(&incoming, "4.9.3").unwrap();
        fs::write(stage.join(HELPER), b"MZ-helper").unwrap();
        create_marker(&stage.join(ROLLBACK_MARKER), b"4.9.3").unwrap();

        let mut install = Install::new(root.path(), &stage);
        install.commit().unwrap();

        assert_eq!(fs::read_to_string(root.path().join(VERSION_FILE)).unwrap(), "4.9.3");
        assert_eq!(fs::read(root.path().join(EXE)).unwrap(), b"MZ-4.9.3");
        assert_eq!(
            fs::read_to_string(root.path().join("assets/data/images.json")).unwrap(),
            "{\"v\":\"4.9.3\"}"
        );
        assert_eq!(fs::read(root.path().join("custom-user.txt")).unwrap(), b"keep-me");

        let launched = Startup::from_args_iter(
            root.path(),
            ["--updated".into(), stage.as_os_str().to_os_string()],
        )
        .expect("launched previous binary must recognize rollback stage");
        assert!(matches!(launched.status(), Status::RolledBack));

        // If the previous version fails health check, Install::rollback restores 4.9.4 cleanly.
        install.rollback().unwrap();
        assert_eq!(fs::read_to_string(root.path().join(VERSION_FILE)).unwrap(), "4.9.4");
        assert_eq!(fs::read(root.path().join(EXE)).unwrap(), b"MZ-4.9.4");
        assert_eq!(fs::read(root.path().join("custom-user.txt")).unwrap(), b"keep-me");
    }

    #[test]
    fn updater_tracks_target_version_across_available_downloading_restarting_and_error() {
        let mut u = Updater::new(Status::Idle);
        assert_eq!(u.target_version(), None);

        // Checked Available -> records target version.
        let (tx, rx) = mpsc::channel();
        tx.send(Event::Checked(Ok(Check::Available(test_release("5.8.0", "Notes", 4096)))))
            .unwrap();
        u.receiver = Some(rx);
        assert!(!u.poll(|_| Ok(())));
        assert_eq!(u.target_version(), Some(&Version::new(5, 8, 0)));

        // Transitioning into Downloading -> Prepared Ok -> Restarting keeps target version intact!
        let (tx_p, rx_p) = mpsc::channel();
        let stage = tempfile::tempdir().unwrap();
        tx_p.send(Event::Prepared(Ok(stage))).unwrap();
        u.status = Status::Downloading(Arc::new(AtomicU64::new(2048)), 4096);
        u.receiver = Some(rx_p);
        u.test_skip_helper_spawn = true;
        assert_eq!(u.target_version(), Some(&Version::new(5, 8, 0)));
        assert!(u.poll(|_| Ok(())));
        assert!(matches!(u.status, Status::Restarting));
        assert_eq!(u.target_version(), Some(&Version::new(5, 8, 0)));

        // Download error retains target version so error modal still shows which version failed.
        let (tx_e, rx_e) = mpsc::channel();
        tx_e.send(Event::Prepared(Err("network timeout".into()))).unwrap();
        u.status = Status::Downloading(Arc::new(AtomicU64::new(100)), 4096);
        u.receiver = Some(rx_e);
        assert!(!u.poll(|_| Ok(())));
        assert!(matches!(u.status, Status::Error(_)));
        assert_eq!(u.target_version(), Some(&Version::new(5, 8, 0)));

        // New check returning Current clears target version cleanly.
        let (tx_c, rx_c) = mpsc::channel();
        tx_c.send(Event::Checked(Ok(Check::Current))).unwrap();
        u.receiver = Some(rx_c);
        assert!(!u.poll(|_| Ok(())));
        assert!(matches!(u.status, Status::Current));
        assert_eq!(u.target_version(), None);

        // cancel_rollback clears RollbackAvailable target version.
        let mut rb = Updater::new(Status::RollbackAvailable(test_release("5.6.0", "", 1024)));
        assert_eq!(rb.target_version(), Some(&Version::new(5, 6, 0)));
        rb.cancel_rollback();
        assert_eq!(rb.target_version(), None);
    }

    #[test]
    fn previous_release_pagination_walks_pages_and_stops_early() {
        let current = Version::new(4, 9, 4);

        // 1. Page 1 has 100 newer/current releases, Page 2 has older releases (v4.9.1, v4.9.2),
        //    Page 3 (< 100 releases) has v4.9.3 -> picks strictly highest v4.9.3 and stops after Page 3!
        let mut seen_pages = Vec::new();
        let picked = find_previous_release_paginated(&current, 3, 10, |page| {
            seen_pages.push(page);
            match page {
                1 => Ok(Some(vec![release("v5.2.0"), release("v5.1.0"), release("v4.9.4")])),
                2 => Ok(Some(vec![release("v4.9.2"), release("v4.9.1"), release("v4.8.0")])),
                3 => Ok(Some(vec![release("v4.9.3"), release("v4.6.0")])), // < per_page -> early stop
                _ => panic!("pagination must stop early once a page has < per_page releases"),
            }
        })
        .unwrap()
        .expect("should find compatible predecessor across pages");
        assert_eq!(seen_pages, vec![1, 2, 3]);
        assert_eq!(picked.version, Version::new(4, 9, 3));

        // 2. Single partial page (< per_page) stops after page 1.
        let mut single_pages = Vec::new();
        let p1 = find_previous_release_paginated(&current, 100, 10, |page| {
            single_pages.push(page);
            Ok(Some(vec![release("v4.9.4"), release("v4.9.2")]))
        })
        .unwrap()
        .unwrap();
        assert_eq!(single_pages, vec![1]);
        assert_eq!(p1.version, Version::new(4, 9, 2));

        // 3. Respects `max_pages` upper bound when every page is full.
        let mut bounded_pages = Vec::new();
        let none = find_previous_release_paginated(&current, 2, 3, |page| {
            bounded_pages.push(page);
            Ok(Some(vec![release("v5.0.0"), release("v5.0.1")]))
        })
        .unwrap();
        assert_eq!(bounded_pages, vec![1, 2, 3]);
        assert!(none.is_none());

        // 4. Invalid older candidate on page 1 is recovered by a valid candidate on page 2,
        //    while invalid-only older candidates across all pages return Err.
        let mk_broken_493 = || {
            let mut r = release("v4.9.3");
            r.assets[0].digest = None;
            r
        };
        let recovered = find_previous_release_paginated(&current, 2, 5, |page| match page {
            1 => Ok(Some(vec![release("v4.9.4"), mk_broken_493()])),
            2 => Ok(Some(vec![release("v4.9.0")])),
            _ => Ok(None),
        })
        .unwrap()
        .unwrap();
        assert_eq!(recovered.version, Version::new(4, 9, 0));

        let invalid_only = find_previous_release_paginated(&current, 2, 5, |page| match page {
            1 => Ok(Some(vec![release("v4.9.4"), mk_broken_493()])),
            2 => Ok(Some(vec![release("v4.5.3")])),
            _ => Ok(None),
        });
        assert!(invalid_only.is_err());
    }
}
