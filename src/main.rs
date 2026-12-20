#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bloodweb;
mod capture;
mod config;
mod cv_util;
mod desktop_wallpaper;
mod diag_log;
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
mod perk_artwork;
mod portrait_assets;
mod portrait_framing;
mod small_overlays;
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
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentThread, SetThreadInformation, SetThreadPriority,
    ThreadPowerThrottling, THREAD_POWER_THROTTLING_CURRENT_VERSION,
    THREAD_POWER_THROTTLING_EXECUTION_SPEED, THREAD_POWER_THROTTLING_STATE,
    THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_LOWEST,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

const MAX_LAUNCH_LOG_BYTES: usize = 256 * 1024;
static LAUNCH_LOG_STATE: std::sync::Mutex<Option<(PathBuf, usize)>> = std::sync::Mutex::new(None);

/// Lowers the current background thread's scheduling priority so overlay CV/OCR/logging
/// never preempts Dead by Daylight's render or input threads on P-cores.
/// When `eco_qos == true`, also opts into Windows 11 EcoQoS (`THREAD_POWER_THROTTLING_EXECUTION_SPEED`)
/// so Intel Thread Director steers heavy OCR/vision bursts onto E-cores automatically.
pub fn set_background_thread_priority(eco_qos: bool) {
    unsafe {
        let thread = GetCurrentThread();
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

struct SingleInstanceGuard(HANDLE);

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

fn acquire_single_instance() -> Option<SingleInstanceGuard> {
    let name: Vec<u16> = "Local\\DBDOverlaySuite_SingleInstance_v4\0"
        .encode_utf16()
        .collect();
    unsafe {
        let handle = CreateMutexW(None, false, PCWSTR(name.as_ptr())).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            return None;
        }
        Some(SingleInstanceGuard(handle))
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

fn main() -> eframe::Result<()> {
    if updater::maybe_run_helper() {
        return Ok(());
    }
    let _instance_guard = match acquire_single_instance() {
        Some(g) => g,
        None => {
            log_step("EXIT: Another instance of DBDOverlaySuite is already running.");
            return Ok(());
        }
    };
    init_launch_log();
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
    let saved_win = glass_scene::load_normal_window_geometry();
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title(format!("DBD Overlay Suite — Rust Edition v{}", updater::VERSION))
        .with_transparent(true)
        .with_inner_size(
            saved_win.map_or([1060.0, 710.0], |w| [w.width, w.height]),
        )
        .with_min_inner_size([860.0, 580.0]);
    if let Some(w) = saved_win {
        if w.is_on_active_monitor() {
            viewport = viewport.with_position([w.x, w.y]);
        }
        if w.maximized {
            viewport = viewport.with_maximized(true);
        }
    }
    // Disable eframe's built-in window persistence (`persist_window: false`) because on Windows
    // an iconic/minimized window (including auto-minimized behind fullscreen DBD) reports
    // `0x0` size and `(-32000, -32000)` position, corrupting `app.ron` on close or autosave.
    // Non-minimized geometry is tracked and persisted safely via `glass_scene::window.json`.
    let options = eframe::NativeOptions {
        viewport,
        persistence_path,
        persist_window: false,
        ..Default::default()
    };

    eframe::run_native(
        "DBD Overlay Suite",
        options,
        Box::new(move |cc| Ok(Box::new(ui::DbdSuiteApp::new(cc, root)))),
    )
}


#[cfg(test)]
mod qa_tests;
