use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use image::codecs::png::PngEncoder;
use image::{ColorType, ImageEncoder};
use semver::Version;
use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, Paint, PathBuilder, Pixmap, Point, SpreadMode,
    Stroke as SkiaStroke, Transform,
};
use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK};
use windows::Win32::Storage::FileSystem::{
    MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile,
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STGM_READ, STGM_READWRITE,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, IShellLinkDataList, IShellLinkW, SHChangeNotify, SHGetKnownFolderPath,
    ShellLink, KF_FLAG_DEFAULT, SHCNE_DELETE, SHCNE_UPDATEDIR, SHCNE_UPDATEITEM, SHCNF_PATHW,
    SLDF_RUNAS_USER, SLGP_RAWPATH,
};

pub const SHORTCUT_FILE_NAME: &str = "DBD Overlay Suite.lnk";
const ICON_FILE_PREFIX: &str = "dbd-overlay";
const ICON_FILE_NAME: &str = "dbd-overlay.ico";
const DESCRIPTION_PREFIX: &str = "DBD Overlay Suite";
const EXE_FILE_NAME: &str = "DBDOverlaySuite.exe";
const ADMIN_BAT_NAME: &str = "run-admin.bat";

// Serializes in-process COM `.lnk` / `.ico` operations so startup auto-sync and user clicks in
// Settings can never contend on the same shortcut file simultaneously.
static SHORTCUT_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShortcutStatus {
    Missing,
    UpToDate,
    Outdated,
    Unrelated,
    Unavailable(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutInfo {
    pub target_path: PathBuf,
    pub working_dir: PathBuf,
    pub arguments: String,
    pub icon_path: PathBuf,
    pub icon_index: i32,
    pub description: String,
    pub run_as_admin: bool,
}

struct ComGuard(bool);

impl ComGuard {
    fn init() -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr == S_OK || hr == S_FALSE {
            Ok(Self(true))
        } else if hr == RPC_E_CHANGED_MODE {
            Ok(Self(false))
        } else {
            Err(format!("Не удалось инициализировать COM ({hr})."))
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

fn to_wide(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

fn from_wide_buf(buf: &[u16]) -> OsString {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    OsString::from_wide(&buf[..len])
}

/// Expands Windows `%VAR%` environment placeholders inside paths read from `.lnk` files
/// (e.g. `%USERPROFILE%\...` or `%TEMP%\...`) so path comparisons and target checks match disk paths.
fn expand_env_vars(raw: &str) -> String {
    if !raw.contains('%') {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let var_name = &after[..end];
            if !var_name.is_empty() && !var_name.contains(['\\', '/']) {
                if let Ok(val) = std::env::var(var_name) {
                    out.push_str(&val);
                    rest = &after[end + 1..];
                    continue;
                }
            }
        }
        out.push('%');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn expanded_path_from_wide(buf: &[u16]) -> PathBuf {
    let raw = from_wide_buf(buf);
    let lossy = raw.to_string_lossy();
    if lossy.contains('%') {
        PathBuf::from(expand_env_vars(&lossy))
    } else {
        PathBuf::from(raw)
    }
}

fn is_transient_com_lock(err: &windows::core::Error) -> bool {
    let hr = err.code().0 as u32;
    let win32 = hr & 0xFFFF;
    // ERROR_ACCESS_DENIED (5), ERROR_SHARING_VIOLATION (32), ERROR_LOCK_VIOLATION (33),
    // STG_E_ACCESSDENIED (0x80030005), STG_E_SHAREVIOLATION (0x80030020), STG_E_LOCKVIOLATION (0x80030021)
    matches!(
        hr,
        0x8003_0005 | 0x8003_0020 | 0x8003_0021 | 0x8007_0005 | 0x8007_0020 | 0x8007_0021
    ) || matches!(win32, 5 | 32 | 33)
}

fn retry_com_op<T, F: FnMut() -> windows::core::Result<T>>(
    mut op: F,
) -> windows::core::Result<T> {
    let mut last_err = None;
    for attempt in 0..6u32 {
        match op() {
            Ok(v) => return Ok(v),
            Err(err) if is_transient_com_lock(&err) && attempt < 5 => {
                last_err = Some(err);
                std::thread::sleep(std::time::Duration::from_millis(45));
            }
            Err(err) => return Err(err),
        }
    }
    Err(last_err.unwrap())
}

fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

fn normalize_win_path(path: &Path) -> String {
    let clean = fs::canonicalize(path)
        .map(|p| strip_verbatim_prefix(&p))
        .unwrap_or_else(|_| {
            // If the target itself does not exist (e.g. moved/deleted folder or synthetic path),
            // canonicalize the deepest existing ancestor so 8.3 short names (`PROFES~1`) and
            // symlinks/junctions still normalize consistently with existing paths.
            let stripped = strip_verbatim_prefix(path);
            let mut tail: Vec<&std::ffi::OsStr> = Vec::new();
            let mut cur = stripped.as_path();
            while let Some(parent) = cur.parent() {
                if let Some(name) = cur.file_name() {
                    tail.push(name);
                }
                if let Ok(canon) = fs::canonicalize(parent) {
                    let mut out = strip_verbatim_prefix(&canon);
                    for seg in tail.into_iter().rev() {
                        out.push(seg);
                    }
                    return out;
                }
                cur = parent;
            }
            stripped
        });
    let mut s = clean.to_string_lossy().replace('/', "\\");
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s.to_lowercase()
}

fn paths_equal(a: &Path, b: &Path) -> bool {
    !a.as_os_str().is_empty()
        && !b.as_os_str().is_empty()
        && normalize_win_path(a) == normalize_win_path(b)
}

pub fn shortcut_path(desktop_dir: &Path) -> PathBuf {
    desktop_dir.join(SHORTCUT_FILE_NAME)
}

pub fn description_for_version(version: &str) -> String {
    format!("{DESCRIPTION_PREFIX} v{version}")
}

pub fn parse_description_version(desc: &str) -> Option<Version> {
    let rest = desc.trim().strip_prefix(DESCRIPTION_PREFIX)?.trim();
    let ver = rest.strip_prefix(['v', 'V'])?.trim();
    let token = ver.split_whitespace().next()?;
    Version::parse(token).ok()
}

/// Returns true if a shortcut's target belongs to DBDOverlaySuite (either `DBDOverlaySuite.exe`
/// or `run-admin.bat` in an existing/removed DBDOverlaySuite folder).
pub fn is_managed_target(target: &Path) -> bool {
    let Some(name) = target.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    if name.eq_ignore_ascii_case(EXE_FILE_NAME) {
        return true;
    }
    if name.eq_ignore_ascii_case(ADMIN_BAT_NAME) {
        if !target.exists() {
            return true;
        }
        return target.parent().is_some_and(|dir| {
            dir.join(EXE_FILE_NAME).is_file()
                || dir.join("portable-version.txt").is_file()
                || dir.join("assets").is_dir()
        });
    }
    false
}

/// Stricter target check used when discovering non-canonical (renamed or Explorer-generated)
/// `.lnk` files on the Desktop so a broken unrelated `run-admin.bat` shortcut is never touched.
fn is_managed_renamed_shortcut(info: &ShortcutInfo) -> bool {
    let Some(name) = info.target_path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    if name.eq_ignore_ascii_case(EXE_FILE_NAME) {
        return true;
    }
    if name.eq_ignore_ascii_case(ADMIN_BAT_NAME) {
        if info.description.trim().starts_with(DESCRIPTION_PREFIX) {
            return true;
        }
        let lower_path = info.target_path.to_string_lossy().to_ascii_lowercase();
        if lower_path.contains("dbdoverlay") || lower_path.contains("dbd-overlay") {
            return true;
        }
        return info.target_path.parent().is_some_and(|dir| {
            dir.join(EXE_FILE_NAME).is_file() || dir.join("portable-version.txt").is_file()
        });
    }
    false
}

fn is_cargo_target_dir_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == "target" || lower.ends_with("_target") || lower.ends_with("-target")
}

/// Guards automatic startup/update shortcut syncing so test runners, cargo build artifacts
/// (`target\debug`, `target\release`, custom `CARGO_TARGET_DIR`, cross-target triples),
/// Explorer temporary ZIP previews (`%TEMP%`), and updater staging directories never hijack
/// the user's real desktop shortcut.
pub fn is_auto_sync_eligible_exe(exe_path: &Path) -> bool {
    let Some(name) = exe_path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    if !name.eq_ignore_ascii_case(EXE_FILE_NAME) {
        return false;
    }
    let Some(parent) = exe_path.parent() else {
        return false;
    };
    // Reject anything inside an updater staging tree (`.dbd-overlay-update-*`, including `incoming/`).
    if parent.ancestors().any(|anc| {
        anc.file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|n| n.to_ascii_lowercase().starts_with(".dbd-overlay-update-"))
    }) {
        return false;
    }
    // Reject temporary directories (e.g. double-clicking DBDOverlaySuite.exe inside an unextracted ZIP).
    let temp_norm = normalize_win_path(&std::env::temp_dir());
    let exe_norm = normalize_win_path(exe_path);
    if !temp_norm.is_empty()
        && (exe_norm == temp_norm || exe_norm.starts_with(&format!("{temp_norm}\\")))
    {
        return false;
    }
    if let Some(leaf) = parent.file_name().and_then(|s| s.to_str()) {
        let is_build_profile_dir = matches!(
            leaf.to_ascii_lowercase().as_str(),
            "debug" | "release" | "qa" | "deps" | "examples" | "incremental"
        );
        if is_build_profile_dir {
            let grand = parent.parent();
            let great_grand = grand.and_then(Path::parent);
            let ancestor_is_target = [grand, great_grand].into_iter().flatten().any(|dir| {
                dir.file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(is_cargo_target_dir_name)
                    || dir.join("CACHEDIR.TAG").is_file()
                    || dir.join(".rustc_info.json").is_file()
            });
            if ancestor_is_target || parent.join("deps").is_dir() {
                return false;
            }
        }
    }
    true
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    let k = r * 0.552_284_8;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

fn diamond_path(cx: f32, cy: f32, half: f32) -> Option<tiny_skia::Path> {
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - half);
    pb.line_to(cx + half, cy);
    pb.line_to(cx, cy + half);
    pb.line_to(cx - half, cy);
    pb.close();
    pb.finish()
}

fn render_icon_frame(size: u32) -> Result<Vec<u8>, String> {
    let mut pm = Pixmap::new(size, size).ok_or("Не удалось создать холст иконки.")?;
    let s = size as f32;
    let pad = (s * 0.04).max(1.0);
    let box_w = s - pad * 2.0;
    let radius = box_w * 0.26;

    // 1. Dark smoked-obsidian squircle with subtle deep-slate vertical gradient
    if let Some(bg_path) = rounded_rect_path(pad, pad, box_w, box_w, radius) {
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        if let Some(shader) = LinearGradient::new(
            Point::from_xy(pad, pad),
            Point::from_xy(pad + box_w * 0.4, pad + box_w),
            vec![
                GradientStop::new(0.0, Color::from_rgba8(29, 44, 70, 255)),
                GradientStop::new(0.55, Color::from_rgba8(18, 26, 40, 255)),
                GradientStop::new(1.0, Color::from_rgba8(12, 16, 25, 255)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            paint.shader = shader;
        } else {
            paint.set_color_rgba8(18, 26, 40, 255);
        }
        pm.fill_path(&bg_path, &paint, FillRule::Winding, Transform::identity(), None);

        // Crisp subtle top-lit glass rim
        let rim_w = (s * 0.032).clamp(1.0, 5.0);
        let inset = pad + rim_w * 0.5;
        let inner_w = s - inset * 2.0;
        if let Some(rim_path) =
            rounded_rect_path(inset, inset, inner_w, inner_w, (radius - rim_w * 0.5).max(1.0))
        {
            let mut rim_paint = Paint {
                anti_alias: true,
                ..Default::default()
            };
            rim_paint.set_color_rgba8(168, 206, 255, 118);
            let stroke = SkiaStroke {
                width: rim_w,
                ..Default::default()
            };
            pm.stroke_path(&rim_path, &rim_paint, &stroke, Transform::identity(), None);
        }
    }

    let cx = s * 0.5;
    let cy = s * 0.5;

    // 2. Stylized DBD perk diamond (matches `draw_brand_emblem` in ui_kit/nav_icons.rs)
    let outer_d = box_w * 0.31;
    if let Some(d_path) = diamond_path(cx, cy, outer_d) {
        let mut fill_paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        fill_paint.set_color_rgba8(168, 199, 250, 74);
        pm.fill_path(&d_path, &fill_paint, FillRule::Winding, Transform::identity(), None);

        let mut stroke_paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        stroke_paint.set_color_rgba8(168, 206, 255, 255);
        let stroke = SkiaStroke {
            width: (s * 0.068).clamp(1.3, 14.0),
            line_join: tiny_skia::LineJoin::Miter,
            ..Default::default()
        };
        pm.stroke_path(&d_path, &stroke_paint, &stroke, Transform::identity(), None);
    }

    // 3. Bright crystalline inner core diamond
    let inner_d = outer_d * 0.39;
    if let Some(core_path) = diamond_path(cx, cy, inner_d) {
        let mut core_paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        core_paint.set_color_rgba8(238, 246, 255, 255);
        pm.fill_path(&core_path, &core_paint, FillRule::Winding, Transform::identity(), None);
    }

    // Un-premultiply RGBA for standard PNG encoding
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for px in pm.pixels() {
        let c = px.demultiply();
        rgba.push(c.red());
        rgba.push(c.green());
        rgba.push(c.blue());
        rgba.push(c.alpha());
    }

    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(&rgba, size, size, ColorType::Rgba8.into())
        .map_err(|err| format!("Не удалось закодировать PNG иконки ({err})."))?;
    Ok(png)
}

/// Renders a multi-resolution Windows Vista+ `.ico` (16, 32, 48, 64, 256 px PNG frames)
/// matching the DBD Overlay Suite brand emblem.
pub fn render_app_icon_ico() -> Result<Vec<u8>, String> {
    static CACHED_ICO: OnceLock<Result<Vec<u8>, String>> = OnceLock::new();
    CACHED_ICO
        .get_or_init(|| {
            const SIZES: [u32; 5] = [16, 32, 48, 64, 256];
            let mut frames: Vec<(u32, Vec<u8>)> = Vec::with_capacity(SIZES.len());
            for sz in SIZES {
                frames.push((sz, render_icon_frame(sz)?));
            }
            let count = frames.len() as u16;
            let header_size = 6usize + frames.len() * 16;
            let total_size =
                header_size + frames.iter().map(|(_, data)| data.len()).sum::<usize>();
            let mut out = Vec::with_capacity(total_size);
            // ICONDIR
            out.extend_from_slice(&0u16.to_le_bytes()); // reserved
            out.extend_from_slice(&1u16.to_le_bytes()); // type = 1 (ICO)
            out.extend_from_slice(&count.to_le_bytes());
            // ICONDIRENTRY list
            let mut offset = header_size as u32;
            for (sz, data) in &frames {
                let dim = if *sz >= 256 { 0u8 } else { *sz as u8 };
                out.push(dim); // width
                out.push(dim); // height
                out.push(0); // color count
                out.push(0); // reserved
                out.extend_from_slice(&1u16.to_le_bytes()); // planes
                out.extend_from_slice(&32u16.to_le_bytes()); // bit count
                out.extend_from_slice(&(data.len() as u32).to_le_bytes());
                out.extend_from_slice(&offset.to_le_bytes());
                offset = offset.saturating_add(data.len() as u32);
            }
            for (_, data) in frames {
                out.extend_from_slice(&data);
            }
            Ok(out)
        })
        .clone()
}

fn icon_file_matches(icon_path: &Path) -> bool {
    let Ok(expected) = render_app_icon_ico() else {
        return false;
    };
    fs::read(icon_path).is_ok_and(|disk| disk == expected)
}

pub fn ensure_icon_file(icon_path: &Path) -> Result<(), String> {
    let bytes = render_app_icon_ico()?;
    if fs::read(icon_path).is_ok_and(|disk| disk == bytes) {
        return Ok(());
    }
    let parent = icon_path
        .parent()
        .ok_or("Не найдена папка для сохранения иконки ярлыка.")?;
    fs::create_dir_all(parent).map_err(|err| format!("Не удалось создать папку иконки ({err})."))?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)
        .map_err(|err| format!("Не удалось создать временный файл иконки ({err})."))?;
    tmp.write_all(&bytes)
        .map_err(|err| format!("Не удалось записать файл иконки ({err})."))?;
    tmp.as_file()
        .sync_all()
        .map_err(|err| format!("Не удалось сбросить файл иконки на диск ({err})."))?;
    let tmp_path = tmp.into_temp_path();
    let src_w = to_wide(tmp_path.as_os_str());
    let dst_w = to_wide(icon_path.as_os_str());
    let mut last_err = None;
    for attempt in 0..6u32 {
        match unsafe {
            MoveFileExW(
                PCWSTR(src_w.as_ptr()),
                PCWSTR(dst_w.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        } {
            Ok(()) => {
                let _ = tmp_path.keep();
                cleanup_stale_icon_files(parent, icon_path);
                return Ok(());
            }
            Err(err) => {
                let code = (err.code().0 as u32) & 0xFFFF;
                last_err = Some(err);
                if matches!(code, 5 | 32 | 33) && attempt < 5 {
                    std::thread::sleep(std::time::Duration::from_millis(40));
                    continue;
                }
                break;
            }
        }
    }
    Err(format!(
        "Не удалось обновить файл иконки ({}).",
        last_err.map(|e| e.to_string()).unwrap_or_default()
    ))
}

fn cleanup_stale_icon_files(parent: &Path, active_icon: &Path) {
    let Some(active_name) = active_icon.file_name().and_then(|s| s.to_str()) else {
        return;
    };
    let active_lower = active_name.to_ascii_lowercase();
    if !active_lower.starts_with(ICON_FILE_PREFIX) || !active_lower.ends_with(".ico") {
        return;
    }
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if lower != active_lower
            && lower.ends_with(".ico")
            && (lower == ICON_FILE_NAME || lower.starts_with("dbd-overlay-"))
        {
            let _ = fs::remove_file(&p);
        }
    }
}

fn read_shortcut_unlocked(lnk_path: &Path) -> Result<ShortcutInfo, String> {
    let _com = ComGuard::init()?;
    let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }
        .map_err(|err| format!("Не удалось создать объект ShellLink ({err})."))?;
    let persist: IPersistFile = link
        .cast()
        .map_err(|err| format!("Не удалось получить IPersistFile ({err})."))?;
    let wide_lnk = to_wide(strip_verbatim_prefix(lnk_path).as_os_str());
    retry_com_op(|| unsafe { persist.Load(PCWSTR(wide_lnk.as_ptr()), STGM_READ) })
        .map_err(|err| format!("Не удалось прочитать ярлык ({err})."))?;

    let mut path_buf = [0u16; 1024];
    let mut dir_buf = [0u16; 1024];
    let mut args_buf = [0u16; 1024];
    let mut icon_buf = [0u16; 1024];
    let mut desc_buf = [0u16; 1024];
    let mut icon_index = 0i32;

    unsafe {
        link.GetPath(&mut path_buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
            .map_err(|err| format!("Не удалось прочитать путь ярлыка ({err})."))?;
        link.GetWorkingDirectory(&mut dir_buf)
            .map_err(|err| format!("Не удалось прочитать рабочую папку ярлыка ({err})."))?;
        link.GetArguments(&mut args_buf)
            .map_err(|err| format!("Не удалось прочитать аргументы ярлыка ({err})."))?;
        link.GetIconLocation(&mut icon_buf, &mut icon_index)
            .map_err(|err| format!("Не удалось прочитать иконку ярлыка ({err})."))?;
        link.GetDescription(&mut desc_buf)
            .map_err(|err| format!("Не удалось прочитать описание ярлыка ({err})."))?;
    }

    let run_as_admin = link
        .cast::<IShellLinkDataList>()
        .ok()
        .and_then(|dl| unsafe { dl.GetFlags().ok() })
        .is_some_and(|flags| (flags & (SLDF_RUNAS_USER.0 as u32)) != 0);

    Ok(ShortcutInfo {
        target_path: expanded_path_from_wide(&path_buf),
        working_dir: expanded_path_from_wide(&dir_buf),
        arguments: from_wide_buf(&args_buf).to_string_lossy().into_owned(),
        icon_path: expanded_path_from_wide(&icon_buf),
        icon_index,
        description: from_wide_buf(&desc_buf).to_string_lossy().into_owned(),
        run_as_admin,
    })
}

#[cfg(test)]
pub fn read_shortcut(lnk_path: &Path) -> Result<ShortcutInfo, String> {
    let _guard = SHORTCUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    read_shortcut_unlocked(lnk_path)
}

fn find_existing_shortcut_unlocked(desktop_dir: &Path) -> Option<PathBuf> {
    let canonical = shortcut_path(desktop_dir);
    if canonical.is_file() {
        return Some(canonical);
    }
    let Ok(entries) = fs::read_dir(desktop_dir) else {
        return None;
    };
    let mut lnk_candidates: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
        })
        .take(256)
        .collect();
    lnk_candidates.sort_by_key(|p| {
        p.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
    });
    for candidate in lnk_candidates {
        if let Ok(info) = read_shortcut_unlocked(&candidate) {
            if is_managed_renamed_shortcut(&info) {
                return Some(candidate);
            }
        }
    }
    None
}

fn notify_shell_shortcut_changed(lnk_path: &Path, icon_path: &Path) {
    if is_test_isolated() {
        return;
    }
    let lnk_w = to_wide(strip_verbatim_prefix(lnk_path).as_os_str());
    let icon_w = to_wide(strip_verbatim_prefix(icon_path).as_os_str());
    unsafe {
        SHChangeNotify(
            SHCNE_UPDATEITEM,
            SHCNF_PATHW,
            Some(icon_w.as_ptr().cast()),
            None,
        );
        SHChangeNotify(
            SHCNE_UPDATEITEM,
            SHCNF_PATHW,
            Some(lnk_w.as_ptr().cast()),
            None,
        );
        if let Some(dir) = lnk_path.parent() {
            let dir_w = to_wide(strip_verbatim_prefix(dir).as_os_str());
            SHChangeNotify(
                SHCNE_UPDATEDIR,
                SHCNF_PATHW,
                Some(dir_w.as_ptr().cast()),
                None,
            );
        }
    }
}

fn write_shortcut_unlocked(
    lnk_path: &Path,
    exe_path: &Path,
    icon_path: &Path,
    version: &str,
    force_run_as_admin: Option<bool>,
) -> Result<(), String> {
    let clean_exe = strip_verbatim_prefix(exe_path);
    let working_dir = clean_exe
        .parent()
        .ok_or("Не найдена папка исполняемого файла.")?;
    let clean_lnk = strip_verbatim_prefix(lnk_path);
    let clean_icon = strip_verbatim_prefix(icon_path);
    if !clean_lnk.parent().is_some_and(Path::is_dir) {
        return Err("Папка рабочего стола не найдена.".into());
    }
    ensure_icon_file(&clean_icon)?;

    let _com = ComGuard::init()?;
    let mut link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }
        .map_err(|err| format!("Не удалось создать объект ShellLink ({err})."))?;
    let mut persist: IPersistFile = link
        .cast()
        .map_err(|err| format!("Не удалось получить IPersistFile ({err})."))?;
    let wide_lnk = to_wide(clean_lnk.as_os_str());

    // Load existing .lnk first when updating a managed shortcut in-place so Windows keeps its
    // desktop position and any user-configured flags (e.g. SLDF_RUNAS_USER). If the existing file
    // is corrupt OR belongs to an unrelated program being replaced, start from a fresh ShellLink
    // so foreign elevation/hotkey/ShowCmd properties never leak into DBDOverlaySuite.lnk.
    let mut migrating_from_admin_bat = false;
    if clean_lnk.is_file() {
        let mut keep_loaded = false;
        if retry_com_op(|| unsafe { persist.Load(PCWSTR(wide_lnk.as_ptr()), STGM_READWRITE) }).is_ok()
        {
            let mut prev_buf = [0u16; 1024];
            if unsafe {
                link.GetPath(&mut prev_buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
            }
            .is_ok()
            {
                let prev = expanded_path_from_wide(&prev_buf);
                if is_managed_target(&prev) {
                    keep_loaded = true;
                    migrating_from_admin_bat = prev
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.eq_ignore_ascii_case(ADMIN_BAT_NAME));
                }
            }
        }
        if !keep_loaded {
            link = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }
                .map_err(|err| format!("Не удалось создать объект ShellLink ({err})."))?;
            persist = link
                .cast()
                .map_err(|err| format!("Не удалось получить IPersistFile ({err})."))?;
        }
    }

    let wide_exe = to_wide(clean_exe.as_os_str());
    let wide_dir = to_wide(working_dir.as_os_str());
    let wide_empty = to_wide(std::ffi::OsStr::new(""));
    let wide_desc = to_wide(std::ffi::OsStr::new(&description_for_version(version)));
    let wide_icon = to_wide(clean_icon.as_os_str());

    unsafe {
        link.SetPath(PCWSTR(wide_exe.as_ptr()))
            .map_err(|err| format!("Не удалось задать путь к приложению ({err})."))?;
        link.SetWorkingDirectory(PCWSTR(wide_dir.as_ptr()))
            .map_err(|err| format!("Не удалось задать рабочую папку ({err})."))?;
        link.SetArguments(PCWSTR(wide_empty.as_ptr()))
            .map_err(|err| format!("Не удалось очистить аргументы ярлыка ({err})."))?;
        link.SetDescription(PCWSTR(wide_desc.as_ptr()))
            .map_err(|err| format!("Не удалось задать описание ярлыка ({err})."))?;
        link.SetIconLocation(PCWSTR(wide_icon.as_ptr()), 0)
            .map_err(|err| format!("Не удалось задать иконку ярлыка ({err})."))?;
    }

    let target_admin = force_run_as_admin.or(migrating_from_admin_bat.then_some(true));
    if let Some(admin) = target_admin {
        let dl: IShellLinkDataList = link
            .cast()
            .map_err(|err| format!("Не удалось настроить права запуска ярлыка ({err})."))?;
        let mut flags = unsafe { dl.GetFlags() }
            .map_err(|err| format!("Не удалось прочитать флаги ярлыка ({err})."))?;
        let bit = SLDF_RUNAS_USER.0 as u32;
        if admin {
            flags |= bit;
        } else {
            flags &= !bit;
        }
        unsafe { dl.SetFlags(flags) }
            .map_err(|err| format!("Не удалось сохранить флаги ярлыка ({err})."))?;
    }

    retry_com_op(|| unsafe { persist.Save(PCWSTR(wide_lnk.as_ptr()), true) })
        .map_err(|err| format!("Не удалось сохранить ярлык на рабочий стол ({err})."))?;
    notify_shell_shortcut_changed(&clean_lnk, &clean_icon);
    Ok(())
}

/// Creates a new shortcut or updates an existing shortcut in-place (preserving desktop icon
/// position and user-configured Windows shortcut flags such as Run as Administrator).
#[cfg(test)]
pub fn write_shortcut(
    lnk_path: &Path,
    exe_path: &Path,
    icon_path: &Path,
    version: &str,
    force_run_as_admin: Option<bool>,
) -> Result<(), String> {
    let _guard = SHORTCUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    write_shortcut_unlocked(lnk_path, exe_path, icon_path, version, force_run_as_admin)
}

fn shortcut_matches(info: &ShortcutInfo, exe_path: &Path, working_dir: &Path, icon_path: &Path, version: &str) -> bool {
    paths_equal(&info.target_path, exe_path)
        && paths_equal(&info.working_dir, working_dir)
        && info.arguments.trim().is_empty()
        && paths_equal(&info.icon_path, icon_path)
        && info.icon_index == 0
        && info.description == description_for_version(version)
        && icon_file_matches(icon_path)
}

pub fn inspect_shortcut_in(
    desktop_dir: &Path,
    exe_path: &Path,
    icon_path: &Path,
    version: &str,
) -> ShortcutStatus {
    let _guard = SHORTCUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(lnk) = find_existing_shortcut_unlocked(desktop_dir) else {
        return ShortcutStatus::Missing;
    };
    let Ok(info) = read_shortcut_unlocked(&lnk) else {
        return ShortcutStatus::Outdated;
    };
    if !is_managed_target(&info.target_path) {
        return ShortcutStatus::Unrelated;
    }
    let Some(working_dir) = exe_path.parent() else {
        return ShortcutStatus::Unavailable("Не найдена папка приложения.".into());
    };
    if shortcut_matches(&info, exe_path, working_dir, icon_path, version) {
        ShortcutStatus::UpToDate
    } else {
        ShortcutStatus::Outdated
    }
}

/// Automatically updates an existing DBDOverlaySuite desktop shortcut (e.g. after an in-place
/// auto-update, a manual move/upgrade to a new portable folder, or an icon refresh).
///
/// Guarantees:
/// - Never recreates a shortcut the user deleted.
/// - Never hijacks a shortcut pointing to an unrelated application.
/// - Never downgrades a shortcut pointing to an existing newer version on disk (unless `force_on_update`).
/// - Preserves user shortcut customizations (custom `.lnk` name, icon position, Run as Administrator flag).
pub fn sync_existing_shortcut_in(
    desktop_dir: &Path,
    exe_path: &Path,
    icon_path: &Path,
    version: &str,
    force_on_update: bool,
) -> Result<bool, String> {
    let _guard = SHORTCUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(lnk) = find_existing_shortcut_unlocked(desktop_dir) else {
        return Ok(false);
    };
    let info = match read_shortcut_unlocked(&lnk) {
        Ok(info) => info,
        Err(_) => return Ok(false),
    };
    if !is_managed_target(&info.target_path) {
        return Ok(false);
    }

    if !force_on_update
        && !paths_equal(&info.target_path, exe_path)
        && info.target_path.is_file()
    {
        if let (Some(existing_ver), Ok(current_ver)) = (
            parse_description_version(&info.description),
            Version::parse(version),
        ) {
            if existing_ver > current_ver {
                return Ok(false);
            }
        }
    }

    let up_to_date = exe_path
        .parent()
        .is_some_and(|wd| shortcut_matches(&info, exe_path, wd, icon_path, version));
    if up_to_date {
        if force_on_update {
            notify_shell_shortcut_changed(&lnk, icon_path);
        }
        return Ok(false);
    }

    write_shortcut_unlocked(&lnk, exe_path, icon_path, version, None)?;
    Ok(true)
}

pub fn remove_shortcut_in(desktop_dir: &Path) -> Result<bool, String> {
    let _guard = SHORTCUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(lnk) = find_existing_shortcut_unlocked(desktop_dir) else {
        return Ok(false);
    };
    if let Ok(info) = read_shortcut_unlocked(&lnk) {
        if !is_managed_target(&info.target_path) {
            return Err("Ярлык на рабочем столе указывает на другую программу и не был удалён.".into());
        }
    }
    fs::remove_file(&lnk).map_err(|err| format!("Не удалось удалить ярлык ({err})."))?;
    if !is_test_isolated() {
        let lnk_w = to_wide(strip_verbatim_prefix(&lnk).as_os_str());
        unsafe {
            SHChangeNotify(SHCNE_DELETE, SHCNF_PATHW, Some(lnk_w.as_ptr().cast()), None);
        }
    }
    Ok(true)
}

/// Resolves the user's actual Windows Desktop directory (including OneDrive Known Folder Move).
pub fn desktop_dir() -> Result<PathBuf, String> {
    let pwstr = unsafe { SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None) }
        .map_err(|err| format!("Не удалось определить папку рабочего стола ({err})."))?;
    let path = unsafe {
        let res = pwstr
            .to_string()
            .map(PathBuf::from)
            .map_err(|err| format!("Некорректный путь рабочего стола ({err})."));
        CoTaskMemFree(Some(pwstr.0.cast()));
        res
    }?;
    if !path.is_dir() {
        return Err("Папка рабочего стола недоступна.".into());
    }
    Ok(path)
}

/// Returns a content-hashed icon path (`dbd-overlay-<8hex>.ico`) inside `%APPDATA%\DBDOverlaySuite`
/// so future icon artwork updates bypass Windows Explorer's path-keyed icon cache immediately.
pub fn default_icon_path() -> PathBuf {
    let name = match render_app_icon_ico() {
        Ok(bytes) => {
            let mut h: u64 = 0xcbf2_9ce4_8422_2325;
            for b in bytes {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
            format!("{ICON_FILE_PREFIX}-{:08x}.ico", (h as u32) ^ ((h >> 32) as u32))
        }
        Err(_) => ICON_FILE_NAME.to_owned(),
    };
    crate::config::Config::app_dir().join(name)
}

pub fn is_test_isolated() -> bool {
    cfg!(test) || std::env::var_os("DBD_OVERLAY_TEST_APPDATA").is_some()
}

pub fn inspect_desktop_shortcut() -> ShortcutStatus {
    if is_test_isolated() {
        return ShortcutStatus::Missing;
    }
    let Ok(desktop) = desktop_dir() else {
        return ShortcutStatus::Unavailable("Папка рабочего стола недоступна.".into());
    };
    let Ok(exe) = std::env::current_exe() else {
        return ShortcutStatus::Unavailable("Не удалось определить путь к DBDOverlaySuite.exe.".into());
    };
    inspect_shortcut_in(&desktop, &exe, &default_icon_path(), crate::updater::VERSION)
}

pub fn create_or_update_desktop_shortcut() -> Result<ShortcutStatus, String> {
    if is_test_isolated() {
        return Err("Создание ярлыка отключено в изолированном тестовом режиме.".into());
    }
    let desktop = desktop_dir()?;
    let exe = std::env::current_exe()
        .map_err(|err| format!("Не удалось определить путь к DBDOverlaySuite.exe ({err})."))?;
    let icon = default_icon_path();
    let target_lnk = {
        let _guard = SHORTCUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let lnk = find_existing_shortcut_unlocked(&desktop)
            .unwrap_or_else(|| shortcut_path(&desktop));
        write_shortcut_unlocked(&lnk, &exe, &icon, crate::updater::VERSION, None)?;
        lnk
    };
    let _ = target_lnk;
    Ok(inspect_shortcut_in(&desktop, &exe, &icon, crate::updater::VERSION))
}

pub fn remove_desktop_shortcut() -> Result<ShortcutStatus, String> {
    if is_test_isolated() {
        return Ok(ShortcutStatus::Missing);
    }
    let desktop = desktop_dir()?;
    let _ = remove_shortcut_in(&desktop)?;
    Ok(inspect_desktop_shortcut())
}

/// Runs once on app startup (and after `--updated` relaunch) on a background thread.
/// Automatically updates an existing desktop shortcut to the current executable, icon, and version.
pub fn sync_on_startup(after_update: bool) -> (ShortcutStatus, bool) {
    if is_test_isolated() {
        return (ShortcutStatus::Missing, false);
    }
    let desktop = match desktop_dir() {
        Ok(d) => d,
        Err(err) => return (ShortcutStatus::Unavailable(err), false),
    };
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(err) => return (ShortcutStatus::Unavailable(err.to_string()), false),
    };
    let icon = default_icon_path();
    let mut updated = false;
    if is_auto_sync_eligible_exe(&exe) {
        match sync_existing_shortcut_in(&desktop, &exe, &icon, crate::updater::VERSION, after_update)
        {
            Ok(true) => {
                updated = true;
                crate::log_step(&format!(
                    "SHORTCUT: synced desktop shortcut to {} (v{})",
                    exe.display(),
                    crate::updater::VERSION
                ));
            }
            Ok(false) => {}
            Err(err) => crate::log_step(&format!("SHORTCUT: sync failed: {err}")),
        }
    }
    let status = inspect_shortcut_in(&desktop, &exe, &icon, crate::updater::VERSION);
    (status, updated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{
        DestroyIcon, LoadImageW, HICON, IMAGE_ICON, LR_LOADFROMFILE,
    };

    #[test]
    fn creates_reads_and_removes_desktop_shortcut_with_cyrillic_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let desktop = tmp.path().join("Рабочий стол Тест");
        let app_dir = tmp.path().join("Папка Игры v4.9.4");
        fs::create_dir_all(&desktop).unwrap();
        fs::create_dir_all(&app_dir).unwrap();
        let exe = app_dir.join(EXE_FILE_NAME);
        let icon = tmp.path().join("Данные").join(ICON_FILE_NAME);
        fs::write(&exe, b"MZ").unwrap();

        assert_eq!(
            inspect_shortcut_in(&desktop, &exe, &icon, "4.9.4"),
            ShortcutStatus::Missing
        );

        let lnk = shortcut_path(&desktop);
        write_shortcut(&lnk, &exe, &icon, "4.9.4", None).unwrap();
        assert!(lnk.is_file());
        assert!(icon.is_file());

        let info = read_shortcut(&lnk).unwrap();
        assert!(paths_equal(&info.target_path, &exe));
        assert!(paths_equal(&info.working_dir, &app_dir));
        assert!(paths_equal(&info.icon_path, &icon));
        assert_eq!(info.icon_index, 0);
        assert_eq!(info.description, "DBD Overlay Suite v4.9.4");
        assert!(!info.run_as_admin);
        assert_eq!(
            inspect_shortcut_in(&desktop, &exe, &icon, "4.9.4"),
            ShortcutStatus::UpToDate
        );

        assert!(remove_shortcut_in(&desktop).unwrap());
        assert!(!lnk.exists());
        assert!(!remove_shortcut_in(&desktop).unwrap());
        assert_eq!(
            inspect_shortcut_in(&desktop, &exe, &icon, "4.9.4"),
            ShortcutStatus::Missing
        );
    }

    #[test]
    fn generated_app_icon_is_valid_windows_ico_loadable_by_win32() {
        let bytes = render_app_icon_ico().unwrap();
        assert!(bytes.len() > 256);
        assert_eq!(&bytes[0..6], &[0, 0, 1, 0, 5, 0]); // ICO header with 5 frames

        let tmp = tempfile::tempdir().unwrap();
        let icon = tmp.path().join(ICON_FILE_NAME);
        ensure_icon_file(&icon).unwrap();
        let wide = to_wide(icon.as_os_str());
        for sz in [16, 32, 48, 256] {
            let handle = unsafe { LoadImageW(None, PCWSTR(wide.as_ptr()), IMAGE_ICON, sz, sz, LR_LOADFROMFILE) }
                .unwrap_or_else(|e| panic!("Win32 LoadImageW failed at {sz}px: {e}"));
            assert!(!handle.is_invalid());
            unsafe {
                let _ = DestroyIcon(HICON(handle.0));
            }
        }
    }

    #[test]
    fn sync_updates_shortcut_on_in_place_version_bump_and_preserves_admin_flag() {
        let tmp = tempfile::tempdir().unwrap();
        let desktop = tmp.path().join("Desktop");
        let app_dir = tmp.path().join("DBDOverlaySuite-Portable");
        fs::create_dir_all(&desktop).unwrap();
        fs::create_dir_all(&app_dir).unwrap();
        let exe = app_dir.join(EXE_FILE_NAME);
        let icon = tmp.path().join(ICON_FILE_NAME);
        fs::write(&exe, b"MZ").unwrap();

        let lnk = shortcut_path(&desktop);
        write_shortcut(&lnk, &exe, &icon, "4.9.4", Some(true)).unwrap();
        assert!(read_shortcut(&lnk).unwrap().run_as_admin);
        assert_eq!(
            inspect_shortcut_in(&desktop, &exe, &icon, "4.9.5"),
            ShortcutStatus::Outdated
        );

        // Simulate post-update sync to v4.9.5 (force_on_update = true)
        assert!(sync_existing_shortcut_in(&desktop, &exe, &icon, "4.9.5", true).unwrap());
        let updated = read_shortcut(&lnk).unwrap();
        assert_eq!(updated.description, "DBD Overlay Suite v4.9.5");
        assert!(
            updated.run_as_admin,
            "in-place shortcut update must preserve user's Run as Administrator flag"
        );
        assert_eq!(
            inspect_shortcut_in(&desktop, &exe, &icon, "4.9.5"),
            ShortcutStatus::UpToDate
        );

        // Second non-forced sync is a no-op
        assert!(!sync_existing_shortcut_in(&desktop, &exe, &icon, "4.9.5", false).unwrap());
    }

    #[test]
    fn sync_repoints_shortcut_on_manual_upgrade_folder_move_and_run_admin_bat() {
        let tmp = tempfile::tempdir().unwrap();
        let desktop = tmp.path().join("Desktop");
        let dir_old = tmp.path().join("DBD-4.9.4");
        let dir_new = tmp.path().join("DBD-4.10.0");
        let dir_moved = tmp.path().join("DBD-Moved");
        fs::create_dir_all(&desktop).unwrap();
        fs::create_dir_all(&dir_old).unwrap();
        fs::create_dir_all(&dir_new).unwrap();
        fs::create_dir_all(&dir_moved).unwrap();

        let exe_old = dir_old.join(EXE_FILE_NAME);
        let bat_old = dir_old.join(ADMIN_BAT_NAME);
        let exe_new = dir_new.join(EXE_FILE_NAME);
        let exe_moved = dir_moved.join(EXE_FILE_NAME);
        let icon = tmp.path().join(ICON_FILE_NAME);
        fs::write(&exe_old, b"MZ").unwrap();
        fs::write(&bat_old, b"@echo off").unwrap();
        fs::write(&exe_new, b"MZ").unwrap();
        fs::write(&exe_moved, b"MZ").unwrap();

        // 1. Existing shortcut pointing to old run-admin.bat migrates cleanly to new EXE + SLDF_RUNAS_USER!
        let lnk = shortcut_path(&desktop);
        write_shortcut(&lnk, &bat_old, &icon, "4.9.4", None).unwrap();
        assert!(sync_existing_shortcut_in(&desktop, &exe_new, &icon, "4.10.0", false).unwrap());
        let info = read_shortcut(&lnk).unwrap();
        assert!(paths_equal(&info.target_path, &exe_new));
        assert!(paths_equal(&info.working_dir, &dir_new));
        assert_eq!(info.description, "DBD Overlay Suite v4.10.0");
        assert!(info.run_as_admin, "migrating from run-admin.bat must keep elevation");

        // 2. Old folder removed (user moved folder) -> repairs shortcut even on same version!
        fs::remove_file(&exe_new).unwrap();
        assert!(sync_existing_shortcut_in(&desktop, &exe_moved, &icon, "4.10.0", false).unwrap());
        let info_moved = read_shortcut(&lnk).unwrap();
        assert!(paths_equal(&info_moved.target_path, &exe_moved));
        assert!(paths_equal(&info_moved.working_dir, &dir_moved));
    }

    #[test]
    fn sync_never_resurrects_deleted_never_downgrades_and_never_hijacks_unrelated() {
        let tmp = tempfile::tempdir().unwrap();
        let desktop = tmp.path().join("Desktop");
        let dir_old = tmp.path().join("DBD-4.9.4");
        let dir_new = tmp.path().join("DBD-5.0.0");
        let dir_other = tmp.path().join("OtherApp");
        fs::create_dir_all(&desktop).unwrap();
        fs::create_dir_all(&dir_old).unwrap();
        fs::create_dir_all(&dir_new).unwrap();
        fs::create_dir_all(&dir_other).unwrap();

        let exe_old = dir_old.join(EXE_FILE_NAME);
        let exe_new = dir_new.join(EXE_FILE_NAME);
        let other_exe = dir_other.join("other.exe");
        let icon = tmp.path().join(ICON_FILE_NAME);
        fs::write(&exe_old, b"MZ").unwrap();
        fs::write(&exe_new, b"MZ").unwrap();
        fs::write(&other_exe, b"MZ").unwrap();

        // 1. Deleted/missing shortcut must NEVER be resurrected on startup.
        assert!(!sync_existing_shortcut_in(&desktop, &exe_new, &icon, "5.0.0", true).unwrap());
        assert!(!shortcut_path(&desktop).exists());

        // 2. Newer existing install must NEVER be downgraded by accidentally running an older copy.
        write_shortcut(&shortcut_path(&desktop), &exe_new, &icon, "5.0.0", None).unwrap();
        assert!(!sync_existing_shortcut_in(&desktop, &exe_old, &icon, "4.9.4", false).unwrap());
        let info = read_shortcut(&shortcut_path(&desktop)).unwrap();
        assert!(paths_equal(&info.target_path, &exe_new));
        assert_eq!(info.description, "DBD Overlay Suite v5.0.0");

        // 3. Unrelated shortcut sharing the filename must never be overwritten or deleted by auto-sync/remove.
        write_shortcut(&shortcut_path(&desktop), &other_exe, &icon, "1.0.0", None).unwrap();
        assert_eq!(
            inspect_shortcut_in(&desktop, &exe_new, &icon, "5.0.0"),
            ShortcutStatus::Unrelated
        );
        assert!(!sync_existing_shortcut_in(&desktop, &exe_new, &icon, "5.0.0", true).unwrap());
        assert!(remove_shortcut_in(&desktop).is_err());
        assert!(paths_equal(
            &read_shortcut(&shortcut_path(&desktop)).unwrap().target_path,
            &other_exe
        ));

        // 4. Unrelated run-admin.bat (no DBDOverlaySuite files beside it) is NOT managed.
        let other_bat = dir_other.join(ADMIN_BAT_NAME);
        fs::write(&other_bat, b"@echo off").unwrap();
        assert!(!is_managed_target(&other_bat));

        // 5. Corrupt .lnk file is reported Outdated, ignored by auto-sync, and repaired cleanly by explicit write_shortcut.
        let lnk = shortcut_path(&desktop);
        fs::write(&lnk, b"not-a-valid-lnk").unwrap();
        assert_eq!(
            inspect_shortcut_in(&desktop, &exe_new, &icon, "5.0.0"),
            ShortcutStatus::Outdated
        );
        assert!(!sync_existing_shortcut_in(&desktop, &exe_new, &icon, "5.0.0", true).unwrap());
        write_shortcut(&lnk, &exe_new, &icon, "5.0.0", None).unwrap();
        assert_eq!(
            inspect_shortcut_in(&desktop, &exe_new, &icon, "5.0.0"),
            ShortcutStatus::UpToDate
        );
    }

    #[test]
    fn auto_sync_eligible_exe_rejects_dev_targets_and_updater_helpers() {
        assert!(is_auto_sync_eligible_exe(Path::new(
            r"C:\Games\DBDOverlaySuite-Portable\DBDOverlaySuite.exe"
        )));
        assert!(is_auto_sync_eligible_exe(Path::new(
            r"C:\Users\User\dbd-overlay-rs\DBDOverlaySuite.exe"
        )));
        assert!(!is_auto_sync_eligible_exe(Path::new(
            r"C:\repo\target\debug\DBDOverlaySuite.exe"
        )));
        assert!(!is_auto_sync_eligible_exe(Path::new(
            r"C:\repo\target\release\DBDOverlaySuite.exe"
        )));
        assert!(!is_auto_sync_eligible_exe(Path::new(
            r"C:\Games\DBD\.dbd-overlay-update-abc\DBDOverlaySuite.exe"
        )));
        assert!(!is_auto_sync_eligible_exe(Path::new(
            r"C:\Games\DBD\.dbd-overlay-update-abc\update-helper.exe"
        )));
        assert!(!is_auto_sync_eligible_exe(Path::new(
            r"C:\repo\target\debug\deps\DBDOverlaySuite-e456820db7c4156f.exe"
        )));
    }

    #[test]
    fn replacing_unrelated_shortcut_does_not_inherit_run_as_admin_or_stray_flags() {
        let tmp = tempfile::tempdir().unwrap();
        let desktop = tmp.path().join("Desktop");
        let app_dir = tmp.path().join("DBD");
        let other_dir = tmp.path().join("OtherAdminTool");
        fs::create_dir_all(&desktop).unwrap();
        fs::create_dir_all(&app_dir).unwrap();
        fs::create_dir_all(&other_dir).unwrap();

        let exe = app_dir.join(EXE_FILE_NAME);
        let other_exe = other_dir.join("admin_tool.exe");
        let icon = tmp.path().join(ICON_FILE_NAME);
        fs::write(&exe, b"MZ").unwrap();
        fs::write(&other_exe, b"MZ").unwrap();

        let lnk = shortcut_path(&desktop);
        // Existing unrelated shortcut has Run as Administrator enabled
        write_shortcut(&lnk, &other_exe, &icon, "1.0.0", Some(true)).unwrap();
        assert!(read_shortcut(&lnk).unwrap().run_as_admin);

        // User explicitly clicks "Replace Shortcut" -> must start clean and NOT inherit other_exe's admin flag
        write_shortcut(&lnk, &exe, &icon, "4.9.4", None).unwrap();
        let replaced = read_shortcut(&lnk).unwrap();
        assert!(paths_equal(&replaced.target_path, &exe));
        assert!(
            !replaced.run_as_admin,
            "replacing an unrelated shortcut must NOT inherit its SLDF_RUNAS_USER flag"
        );
    }

    #[test]
    fn stray_arguments_mark_shortcut_outdated_and_sync_clears_them() {
        let tmp = tempfile::tempdir().unwrap();
        let desktop = tmp.path().join("Desktop");
        let app_dir = tmp.path().join("DBD");
        fs::create_dir_all(&desktop).unwrap();
        fs::create_dir_all(&app_dir).unwrap();
        let exe = app_dir.join(EXE_FILE_NAME);
        let icon = tmp.path().join(ICON_FILE_NAME);
        fs::write(&exe, b"MZ").unwrap();

        let lnk = shortcut_path(&desktop);
        write_shortcut(&lnk, &exe, &icon, "4.9.4", None).unwrap();

        // Inject stray CLI args (e.g. stale `--updated` flag) into the .lnk
        {
            let _com = ComGuard::init().unwrap();
            let link: IShellLinkW =
                unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.unwrap();
            let persist: IPersistFile = link.cast().unwrap();
            let wide_lnk = to_wide(lnk.as_os_str());
            unsafe {
                persist.Load(PCWSTR(wide_lnk.as_ptr()), STGM_READWRITE).unwrap();
                let bad_args = to_wide(std::ffi::OsStr::new("--updated C:\\stale\\stage"));
                link.SetArguments(PCWSTR(bad_args.as_ptr())).unwrap();
                persist.Save(PCWSTR(wide_lnk.as_ptr()), true).unwrap();
            }
        }

        assert_eq!(
            inspect_shortcut_in(&desktop, &exe, &icon, "4.9.4"),
            ShortcutStatus::Outdated,
            "shortcut with stray CLI arguments must be detected as Outdated"
        );
        assert!(
            sync_existing_shortcut_in(&desktop, &exe, &icon, "4.9.4", false).unwrap(),
            "sync must clean stray CLI arguments"
        );
        assert_eq!(
            inspect_shortcut_in(&desktop, &exe, &icon, "4.9.4"),
            ShortcutStatus::UpToDate
        );
    }

    #[test]
    fn auto_sync_rejects_custom_cargo_target_cross_triples_and_temp_zip_previews() {
        assert!(
            !is_auto_sync_eligible_exe(Path::new(
                r"C:\Users\User\.gemini\scratch\cargo_target\release\DBDOverlaySuite.exe"
            )),
            "custom CARGO_TARGET_DIR release binary must not auto-sync"
        );
        assert!(
            !is_auto_sync_eligible_exe(Path::new(
                r"C:\repo\target\x86_64-pc-windows-gnu\release\DBDOverlaySuite.exe"
            )),
            "target/<triple>/release binary must not auto-sync"
        );
        let temp_zip_exe = std::env::temp_dir()
            .join("Temp1_DBDOverlaySuite-Portable.zip")
            .join("DBDOverlaySuite-Portable")
            .join(EXE_FILE_NAME);
        assert!(
            !is_auto_sync_eligible_exe(&temp_zip_exe),
            "Explorer temporary ZIP preview binary must not hijack user's desktop shortcut"
        );
    }

    #[test]
    fn env_var_paths_in_shortcut_are_expanded_and_recognized() {
        let tmp = tempfile::tempdir().unwrap();
        let desktop = tmp.path().join("Desktop");
        let app_dir = tmp.path().join("DBD");
        fs::create_dir_all(&desktop).unwrap();
        fs::create_dir_all(&app_dir).unwrap();
        let exe = app_dir.join(EXE_FILE_NAME);
        let icon = tmp.path().join(ICON_FILE_NAME);
        fs::write(&exe, b"MZ").unwrap();
        ensure_icon_file(&icon).unwrap();

        // Build an equivalent %TEMP%\... path pointing to `exe` (tempfile::tempdir lives under %TEMP%)
        let temp_root = std::env::temp_dir();
        let rel_exe = exe.strip_prefix(&temp_root).unwrap();
        let rel_dir = app_dir.strip_prefix(&temp_root).unwrap();
        let rel_icon = icon.strip_prefix(&temp_root).unwrap();
        let env_exe = format!("%TEMP%\\{}", rel_exe.display());
        let env_dir = format!("%TEMP%\\{}", rel_dir.display());
        let env_icon = format!("%TEMP%\\{}", rel_icon.display());

        let lnk = shortcut_path(&desktop);
        {
            let _com = ComGuard::init().unwrap();
            let link: IShellLinkW =
                unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.unwrap();
            let persist: IPersistFile = link.cast().unwrap();
            let w_exe = to_wide(std::ffi::OsStr::new(&env_exe));
            let w_dir = to_wide(std::ffi::OsStr::new(&env_dir));
            let w_icon = to_wide(std::ffi::OsStr::new(&env_icon));
            let w_desc = to_wide(std::ffi::OsStr::new(&description_for_version("4.9.4")));
            let w_lnk = to_wide(lnk.as_os_str());
            unsafe {
                link.SetPath(PCWSTR(w_exe.as_ptr())).unwrap();
                link.SetWorkingDirectory(PCWSTR(w_dir.as_ptr())).unwrap();
                link.SetIconLocation(PCWSTR(w_icon.as_ptr()), 0).unwrap();
                link.SetDescription(PCWSTR(w_desc.as_ptr())).unwrap();
                persist.Save(PCWSTR(w_lnk.as_ptr()), true).unwrap();
            }
        }

        let info = read_shortcut(&lnk).unwrap();
        assert!(
            paths_equal(&info.target_path, &exe),
            "expected %TEMP% target {:?} to match {:?}",
            info.target_path,
            exe
        );
        assert_eq!(
            inspect_shortcut_in(&desktop, &exe, &icon, "4.9.4"),
            ShortcutStatus::UpToDate
        );
    }

    #[test]
    fn concurrent_write_and_sync_never_fail_with_sharing_violation() {
        let tmp = tempfile::tempdir().unwrap();
        let desktop = tmp.path().join("Desktop");
        let app_dir = tmp.path().join("DBD");
        fs::create_dir_all(&desktop).unwrap();
        fs::create_dir_all(&app_dir).unwrap();
        let exe = app_dir.join(EXE_FILE_NAME);
        let icon = tmp.path().join(ICON_FILE_NAME);
        fs::write(&exe, b"MZ").unwrap();

        let lnk = shortcut_path(&desktop);
        write_shortcut(&lnk, &exe, &icon, "4.9.4", None).unwrap();

        let results: Vec<Result<(), String>> = std::thread::scope(|s| {
            let mut handles = Vec::new();
            for tid in 0..4u32 {
                let desktop = desktop.clone();
                let lnk = lnk.clone();
                let exe = exe.clone();
                let icon = icon.clone();
                handles.push(s.spawn(move || {
                    for iter in 0..5u32 {
                        let ver = if (tid + iter) % 2 == 0 { "4.9.4" } else { "4.9.5" };
                        if tid % 2 == 0 {
                            write_shortcut(&lnk, &exe, &icon, ver, None)?;
                        } else {
                            sync_existing_shortcut_in(&desktop, &exe, &icon, ver, true)?;
                        }
                    }
                    Ok(())
                }));
            }
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        for (idx, res) in results.into_iter().enumerate() {
            assert!(res.is_ok(), "thread {idx} failed under concurrency: {res:?}");
        }
    }

    #[test]
    fn renamed_and_explorer_shortcuts_are_discovered_synced_in_place_and_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let desktop = tmp.path().join("Desktop");
        let dir_old = tmp.path().join("DBD-4.9.4");
        let dir_new = tmp.path().join("DBD-4.9.5");
        let other_dir = tmp.path().join("OtherGame");
        fs::create_dir_all(&desktop).unwrap();
        fs::create_dir_all(&dir_old).unwrap();
        fs::create_dir_all(&dir_new).unwrap();
        fs::create_dir_all(&other_dir).unwrap();

        let exe_old = dir_old.join(EXE_FILE_NAME);
        let exe_new = dir_new.join(EXE_FILE_NAME);
        let other_bat = other_dir.join(ADMIN_BAT_NAME);
        let icon = tmp.path().join(ICON_FILE_NAME);
        fs::write(&exe_old, b"MZ").unwrap();
        fs::write(&exe_new, b"MZ").unwrap();
        fs::write(&other_bat, b"@echo off").unwrap();

        // An unrelated dead run-admin.bat shortcut on Desktop must NEVER be misidentified as ours!
        let unrelated_lnk = desktop.join("Minecraft Admin.lnk");
        {
            let _com = ComGuard::init().unwrap();
            let link: IShellLinkW =
                unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.unwrap();
            let persist: IPersistFile = link.cast().unwrap();
            let w_bat = to_wide(other_bat.as_os_str());
            let w_dir = to_wide(other_dir.as_os_str());
            let w_desc = to_wide(std::ffi::OsStr::new("Minecraft Launcher"));
            let w_lnk = to_wide(unrelated_lnk.as_os_str());
            unsafe {
                link.SetPath(PCWSTR(w_bat.as_ptr())).unwrap();
                link.SetWorkingDirectory(PCWSTR(w_dir.as_ptr())).unwrap();
                link.SetDescription(PCWSTR(w_desc.as_ptr())).unwrap();
                persist.Save(PCWSTR(w_lnk.as_ptr()), true).unwrap();
            }
        }
        fs::remove_file(&other_bat).unwrap();
        assert_eq!(
            inspect_shortcut_in(&desktop, &exe_new, &icon, "4.9.5"),
            ShortcutStatus::Missing
        );
        assert!(!sync_existing_shortcut_in(&desktop, &exe_new, &icon, "4.9.5", true).unwrap());

        // User renamed their DBDOverlaySuite shortcut to "ДБД.lnk" with Run as Admin enabled
        let renamed_lnk = desktop.join("ДБД.lnk");
        write_shortcut(&renamed_lnk, &exe_old, &icon, "4.9.4", Some(true)).unwrap();
        assert_eq!(
            inspect_shortcut_in(&desktop, &exe_new, &icon, "4.9.5"),
            ShortcutStatus::Outdated
        );

        // Auto-sync updates "ДБД.lnk" in-place without creating a duplicate "DBD Overlay Suite.lnk"
        assert!(sync_existing_shortcut_in(&desktop, &exe_new, &icon, "4.9.5", true).unwrap());
        assert!(!shortcut_path(&desktop).exists());
        let info = read_shortcut(&renamed_lnk).unwrap();
        assert!(paths_equal(&info.target_path, &exe_new));
        assert_eq!(info.description, "DBD Overlay Suite v4.9.5");
        assert!(info.run_as_admin);
        assert_eq!(
            inspect_shortcut_in(&desktop, &exe_new, &icon, "4.9.5"),
            ShortcutStatus::UpToDate
        );

        // Remove deletes "ДБД.lnk" and leaves "Minecraft Admin.lnk" untouched
        assert!(remove_shortcut_in(&desktop).unwrap());
        assert!(!renamed_lnk.exists());
        assert!(unrelated_lnk.exists());
    }

    #[test]
    fn default_icon_path_is_content_hashed_and_cleans_stale_icon_files() {
        let p = default_icon_path();
        let name = p.file_name().unwrap().to_str().unwrap();
        assert!(
            name.starts_with("dbd-overlay-") && name.ends_with(".ico") && name.len() == 24,
            "expected hashed icon name dbd-overlay-<8hex>.ico, got {name}"
        );
        assert_eq!(default_icon_path(), p, "icon hash must be deterministic");

        let tmp = tempfile::tempdir().unwrap();
        let legacy = tmp.path().join("dbd-overlay.ico");
        let old_hash = tmp.path().join("dbd-overlay-00000000.ico");
        let unrelated = tmp.path().join("other.ico");
        fs::write(&legacy, b"old").unwrap();
        fs::write(&old_hash, b"old2").unwrap();
        fs::write(&unrelated, b"keep").unwrap();

        let active = tmp.path().join(name);
        ensure_icon_file(&active).unwrap();
        assert!(active.is_file());
        assert!(!legacy.exists(), "legacy dbd-overlay.ico should be cleaned up");
        assert!(!old_hash.exists(), "stale hashed icon should be cleaned up");
        assert!(unrelated.is_file(), "unrelated .ico files must not be deleted");
    }
}
