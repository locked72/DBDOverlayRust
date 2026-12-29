#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bloodweb;
mod capture;
mod config;
mod cv_util;
mod desktop_shortcut;
mod desktop_wallpaper;
mod diag_log;
mod diagnostics;
mod ds_tracker;
mod glass_scene;
mod hex_tracker;
mod i18n;
mod input;
mod map_overlay;
mod match_state;
mod memes;
mod onevone;
mod optical_host;
mod optical_native;
mod overlay;
mod overlay_tools;
mod perf_diag;
mod perk_artwork;
mod portrait_assets;
mod portrait_framing;
mod small_overlays;
mod swf;
mod sync_util;
mod teammate_perks;
mod ui;
mod ui_kit;
mod ui_lens_gl;
mod updater;
mod vision;
mod win_gdi;

use std::io::Write;
use std::path::PathBuf;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcessId, GetCurrentThread, OpenThread, SetThreadInformation,
    SetThreadPriority, ThreadPowerThrottling, THREAD_POWER_THROTTLING_CURRENT_VERSION,
    THREAD_POWER_THROTTLING_EXECUTION_SPEED, THREAD_POWER_THROTTLING_STATE,
    THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_LOWEST, THREAD_QUERY_LIMITED_INFORMATION,
    THREAD_SET_INFORMATION,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

const MAX_LAUNCH_LOG_BYTES: usize = 256 * 1024;
static LAUNCH_LOG_STATE: std::sync::Mutex<Option<(PathBuf, usize)>> = std::sync::Mutex::new(None);

unsafe fn apply_thread_background_priority(thread: windows::Win32::Foundation::HANDLE, eco_qos: bool) {
    let prio = if eco_qos {
        THREAD_PRIORITY_LOWEST
    } else {
        THREAD_PRIORITY_BELOW_NORMAL
    };
    let _ = SetThreadPriority(thread, prio);
    if eco_qos {
        let state = THREAD_POWER_THROTTLING_STATE {
            Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        };
        let _ = SetThreadInformation(
            thread,
            ThreadPowerThrottling,
            std::ptr::from_ref(&state).cast(),
            std::mem::size_of::<THREAD_POWER_THROTTLING_STATE>() as u32,
        );
    }
}

/// Lowers the current background thread's scheduling priority so overlay CV/OCR/logging
/// never preempts Dead by Daylight's render or input threads on P-cores.
/// When `eco_qos == true`, also opts into Windows 11 EcoQoS (`THREAD_POWER_THROTTLING_EXECUTION_SPEED`)
/// so Intel Thread Director steers heavy OCR/vision bursts onto E-cores automatically.
pub fn set_background_thread_priority(eco_qos: bool) {
    unsafe {
        apply_thread_background_priority(GetCurrentThread(), eco_qos);
    }
}

/// Applies `THREAD_PRIORITY_LOWEST` + Windows 11 EcoQoS to every thread in the current process
/// whose OS thread description starts with `name_prefix` (e.g. `"rten-"` for all threads of a
/// multi-threaded RTen OCR Rayon pool, since `ThreadPool::run` only executes on 1 pool thread).
pub fn set_named_threads_eco_qos(name_prefix: &str) -> usize {
    type GetThreadDescriptionFn = unsafe extern "system" fn(
        windows::Win32::Foundation::HANDLE,
        *mut windows::core::PWSTR,
    ) -> windows::core::HRESULT;

    let mut updated = 0usize;
    unsafe {
        let k32_name: Vec<u16> = "kernel32.dll\0".encode_utf16().collect();
        let Ok(k32) = GetModuleHandleW(windows::core::PCWSTR(k32_name.as_ptr())) else {
            return 0;
        };
        let Some(proc_addr) = GetProcAddress(k32, windows::core::s!("GetThreadDescription")) else {
            return 0;
        };
        let get_desc: GetThreadDescriptionFn = std::mem::transmute(proc_addr);

        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) else {
            return 0;
        };
        let pid = GetCurrentProcessId();
        let mut te = THREADENTRY32 {
            dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        if Thread32First(snap, &mut te).is_ok() {
            loop {
                if te.th32OwnerProcessID == pid {
                    if let Ok(h) = OpenThread(
                        THREAD_SET_INFORMATION | THREAD_QUERY_LIMITED_INFORMATION,
                        false,
                        te.th32ThreadID,
                    ) {
                        let mut pwstr = windows::core::PWSTR::null();
                        if get_desc(h, &mut pwstr).is_ok() && !pwstr.is_null() {
                            if let Ok(name) = pwstr.to_string() {
                                if name.starts_with(name_prefix) {
                                    apply_thread_background_priority(h, true);
                                    updated += 1;
                                }
                            }
                            let _ = windows::Win32::Foundation::LocalFree(
                                windows::Win32::Foundation::HLOCAL(pwstr.0.cast()),
                            );
                        }
                        let _ = windows::Win32::Foundation::CloseHandle(h);
                    }
                }
                te.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
                if Thread32Next(snap, &mut te).is_err() {
                    break;
                }
            }
        }
        let _ = windows::Win32::Foundation::CloseHandle(snap);
    }
    updated
}

fn launch_log_path() -> PathBuf {
    config::Config::app_dir().join("launch_debug.log")
}

fn init_launch_log() {
    let p = launch_log_path();
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&p, "");
    if let Ok(mut guard) = LAUNCH_LOG_STATE.lock() {
        *guard = Some((p, 0));
    }
}

pub fn log_step(msg: &str) {
    let Ok(mut guard) = LAUNCH_LOG_STATE.lock() else {
        return;
    };
    let p = launch_log_path();
    let needs_init = guard.as_ref().is_none_or(|(cached, _)| *cached != p);
    if needs_init {
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let len = std::fs::metadata(&p).map(|m| m.len() as usize).unwrap_or(0);
        *guard = Some((p.clone(), len));
    }
    let Some((_, ref mut written)) = *guard else {
        return;
    };
    let line_len = msg.len() + 1;
    let truncate = written.saturating_add(line_len) > MAX_LAUNCH_LOG_BYTES;
    let open = if truncate {
        *written = 0;
        std::fs::OpenOptions::new().create(true).write(true).truncate(true).open(&p)
    } else {
        std::fs::OpenOptions::new().create(true).append(true).open(&p)
    };
    if let Ok(mut f) = open {
        if writeln!(f, "{}", msg).is_ok() {
            *written = written.saturating_add(line_len);
        }
    }
}

pub(crate) struct SingleInstanceGuard(HANDLE);

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

pub(crate) fn acquire_single_instance_with_wait(max_wait: std::time::Duration) -> Option<SingleInstanceGuard> {
    let name: Vec<u16> = "Local\\DBDOverlaySuite_SingleInstance_v4\0"
        .encode_utf16()
        .collect();
    let started = std::time::Instant::now();
    loop {
        unsafe {
            let handle = CreateMutexW(None, false, PCWSTR(name.as_ptr())).ok()?;
            if GetLastError() != ERROR_ALREADY_EXISTS {
                return Some(SingleInstanceGuard(handle));
            }
            let _ = CloseHandle(handle);
        }
        if started.elapsed() >= max_wait {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

fn resolve_project_root() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir.join("assets").is_dir() {
                return dir.to_path_buf();
            }
            if let Some(p2) = dir.parent().and_then(|d| d.parent()) {
                if p2.join("assets").is_dir() {
                    return p2.to_path_buf();
                }
            }
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchMode {
    Normal,
    Updated,
    RolledBack,
    RelaunchAdmin,
}

impl LaunchMode {
    pub fn from_args_iter<I, S>(args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut mode = Self::Normal;
        for arg in args {
            match arg.as_ref() {
                "--updated" => return Self::Updated,
                "--update-rolled-back" => return Self::RolledBack,
                "--relaunch-admin" => mode = Self::RelaunchAdmin,
                _ => {}
            }
        }
        mode
    }

    pub fn single_instance_wait(self) -> std::time::Duration {
        match self {
            Self::Updated | Self::RolledBack => std::time::Duration::from_secs(15),
            Self::RelaunchAdmin => std::time::Duration::from_secs(8),
            Self::Normal => std::time::Duration::ZERO,
        }
    }
}

static LAUNCH_MODE: std::sync::OnceLock<LaunchMode> = std::sync::OnceLock::new();

pub fn launch_mode() -> LaunchMode {
    *LAUNCH_MODE.get().unwrap_or(&LaunchMode::Normal)
}

fn main() -> eframe::Result<()> {
    if updater::maybe_run_helper() {
        return Ok(());
    }
    let launch_mode = LaunchMode::from_args_iter(std::env::args().skip(1));
    let _ = LAUNCH_MODE.set(launch_mode);
    let instance_wait = launch_mode.single_instance_wait();
    let _instance_guard = match acquire_single_instance_with_wait(instance_wait) {
        Some(g) => g,
        None => {
            log_step(&format!(
                "EXIT: Another instance of DBDOverlaySuite is already running (mode={launch_mode:?})."
            ));
            return Ok(());
        }
    };
    init_launch_log();
    if launch_mode != LaunchMode::Normal {
        log_step(&format!("LAUNCH MODE: {launch_mode:?}"));
    }
    perf_diag::init_from_env();
    std::panic::set_hook(Box::new(|info| {
        log_step(&format!("PANIC: {}", info));
    }));
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(install) = exe.parent().filter(|dir| updater::Startup::from_args(dir).is_none()) {
            updater::recover_interrupted(install);
        }
    }
    let root = resolve_project_root();
    let persistence_path = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .map(|path| path.join("DBD Overlay Suite/data/app.ron"));
    let startup_cfg = config::Config::load();
    let saved_win = glass_scene::load_normal_window_geometry();
    let startup_zoom = glass_scene::resolve_startup_ui_zoom(startup_cfg.app_ui_scale, saved_win);
    let viewport = glass_scene::apply_saved_window_geometry_with_zoom(
        eframe::egui::ViewportBuilder::default()
            .with_title(format!("DBD Overlay Suite — Rust Edition v{}", updater::VERSION))
            .with_transparent(true),
        saved_win,
        startup_zoom,
    );
    // Disable eframe's built-in window persistence (`persist_window: false`) AND re-apply our
    // validated geometry inside `window_builder` (which runs AFTER `eframe::load_window_settings`),
    // because eframe 0.31 still loads stale/poisoned `"window"` entries from legacy `app.ron`
    // (`0x0` at `-32000,-32000` -> `64x64` at `0,0`) even when `persist_window` is `false`!
    let options = eframe::NativeOptions {
        viewport,
        persistence_path,
        persist_window: false,
        window_builder: Some(Box::new(move |vb| {
            glass_scene::apply_saved_window_geometry_with_zoom(vb, saved_win, startup_zoom)
        })),
        ..Default::default()
    };

    eframe::run_native(
        "DBD Overlay Suite",
        options,
        Box::new(move |cc| Ok(Box::new(ui::DbdSuiteApp::new(cc, root, startup_cfg, saved_win)))),
    )
}


#[cfg(test)]
mod qa_tests;
