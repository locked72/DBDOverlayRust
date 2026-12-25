//! Resolve Explorer's active monitor wallpaper and display bounds so optical glass works
//! seamlessly over the Windows Desktop without self-capturing our own foreground windows.
use crate::glass_scene::{Source, SourceKind, Surface};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{DesktopWallpaper, IDesktopWallpaper, DWPOS_SPAN};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct Wallpaper {
    pub path: String,
    pub position: i32,
    pub color: u32,
    pub monitor: [i32; 4],
    pub layout: [i32; 4],
}

struct ShellString(PWSTR);
impl Drop for ShellString {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CoTaskMemFree(Some(self.0.0.cast())) }
        }
    }
}

fn query_monitors() -> Option<Vec<Wallpaper>> {
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let result = (|| {
            let shell: IDesktopWallpaper =
                CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL).ok()?;
            let position = shell.GetPosition().ok()?;
            let color = shell.GetBackgroundColor().ok()?.0;
            let virtual_rect = [
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            ];
            let mut list = Vec::new();
            for i in 0..shell.GetMonitorDevicePathCount().ok()? {
                let Ok(raw_id) = shell.GetMonitorDevicePathAt(i) else {
                    continue;
                };
                let id = ShellString(raw_id);
                if id.0.is_null() {
                    continue;
                }
                let id_ptr = PCWSTR(id.0.0);
                let Ok(r) = shell.GetMonitorRECT(id_ptr) else {
                    continue;
                };
                let path = match shell.GetWallpaper(id_ptr) {
                    Ok(raw) => {
                        let file = ShellString(raw);
                        if file.0.is_null() {
                            String::new()
                        } else {
                            file.0.to_string().unwrap_or_default()
                        }
                    }
                    Err(_) => String::new(),
                };
                let monitor = [r.left, r.top, r.right - r.left, r.bottom - r.top];
                if monitor[2] <= 0 || monitor[3] <= 0 {
                    continue;
                }
                list.push(Wallpaper {
                    path,
                    position: position.0,
                    color,
                    monitor,
                    layout: if position == DWPOS_SPAN {
                        virtual_rect
                    } else {
                        monitor
                    },
                });
            }
            (!list.is_empty()).then_some(list)
        })();
        if init.is_ok() {
            CoUninitialize();
        }
        result
    }
}

pub fn monitor_rect_for_point(x: i32, y: i32) -> Option<[i32; 4]> {
    let pt = POINT { x, y };
    unsafe {
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        if hmon.is_invalid() {
            return None;
        }
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hmon, &mut info).as_bool() {
            return None;
        }
        let r = info.rcMonitor;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        (w > 0 && h > 0).then_some([r.left, r.top, w, h])
    }
}

pub fn monitor_rect_for_surfaces(surfaces: &[Surface]) -> Option<[i32; 4]> {
    monitor_rect_for_game_or_surfaces(None, surfaces)
}

/// Picks the monitor hosting `game` when foreground DBD is active and intersects at least one
/// overlay surface; otherwise selects the monitor covering the largest total overlay area
/// (preventing an arbitrary secondary-monitor Timer from starving all primary-monitor overlays).
pub fn monitor_rect_for_game_or_surfaces(
    game: Option<crate::capture::WindowRect>,
    surfaces: &[Surface],
) -> Option<[i32; 4]> {
    if surfaces.is_empty() {
        return None;
    }
    if let Some(g) = game {
        if let Some(mon) = monitor_rect_for_point(g.x + g.width / 2, g.y + g.height / 2) {
            if surfaces.iter().any(|s| s.intersects(mon[0], mon[1], mon[2], mon[3])) {
                return Some(mon);
            }
        }
    }
    let mut best: Option<([i32; 4], i64)> = None;
    for s in surfaces {
        let Some(mon) = monitor_rect_for_point(s.x + s.w / 2, s.y + s.h / 2) else {
            continue;
        };
        if best.is_some_and(|(m, _)| m == mon) {
            continue;
        }
        let area: i64 = surfaces
            .iter()
            .map(|surf| {
                let x0 = surf.x.max(mon[0]);
                let y0 = surf.y.max(mon[1]);
                let x1 = (surf.x + surf.w).min(mon[0] + mon[2]);
                let y1 = (surf.y + surf.h).min(mon[1] + mon[3]);
                i64::from((x1 - x0).max(0)) * i64::from((y1 - y0).max(0))
            })
            .sum();
        if best.is_none_or(|(_, best_area)| area > best_area) {
            best = Some((mon, area));
        }
    }
    best.map(|(m, _)| m)
}

static WALLPAPER_CACHE: OnceLock<Mutex<Option<(Instant, [i32; 4], u64, Vec<Wallpaper>)>>> =
    OnceLock::new();

fn virtual_desktop_rect() -> [i32; 4] {
    unsafe {
        [
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        ]
    }
}

fn cached_monitor_wallpapers() -> Vec<Wallpaper> {
    let vrect = virtual_desktop_rect();
    let display_gen = crate::overlay::display_change_generation();
    let cache_lock = WALLPAPER_CACHE.get_or_init(|| Mutex::new(None));
    let cached = cache_lock.lock().ok().and_then(|g| {
        g.as_ref().and_then(|(t, vr, dg, list)| {
            (t.elapsed() <= Duration::from_secs(12) && *vr == vrect && *dg == display_gen)
                .then(|| list.clone())
        })
    });
    if let Some(list) = cached {
        list
    } else {
        let fresh = query_monitors().unwrap_or_default();
        if let Ok(mut g) = cache_lock.lock() {
            *g = Some((Instant::now(), vrect, display_gen, fresh.clone()));
        }
        fresh
    }
}

fn source_from_wallpaper(wall: Wallpaper) -> Source {
    let [x, y, w, h] = wall.monitor;
    Source {
        kind: SourceKind::Wallpaper,
        id: format!("wallpaper:{x}:{y}:{w}:{h}"),
        x,
        y,
        w,
        h,
        client: wall.monitor,
        win_rect: wall.monitor,
        wallpaper: Some(wall),
    }
}

/// Resolves the wallpaper source anchored strictly to the given physical monitor rect `[x, y, w, h]`.
pub fn wallpaper_source_for_monitor(mon: [i32; 4]) -> Option<Source> {
    if mon[2] <= 0 || mon[3] <= 0 {
        return None;
    }
    let monitors = cached_monitor_wallpapers();
    let wall = monitors
        .into_iter()
        .find(|m| m.monitor == mon)
        .unwrap_or(Wallpaper {
            path: String::new(),
            position: 4,
            color: 0x0018_1412,
            monitor: mon,
            layout: mon,
        });
    Some(source_from_wallpaper(wall))
}

pub fn wallpaper_source(surfaces: &[Surface]) -> Option<Source> {
    if let Some(mon) = monitor_rect_for_surfaces(surfaces) {
        return wallpaper_source_for_monitor(mon);
    }
    let monitors = cached_monitor_wallpapers();
    let first = surfaces.first()?;
    let cx = first.x + first.w / 2;
    let cy = first.y + first.h / 2;
    let wall = monitors
        .iter()
        .find(|m| {
            let [x, y, w, h] = m.monitor;
            cx >= x && cx < x + w && cy >= y && cy < y + h
        })
        .or_else(|| {
            surfaces.iter().find_map(|s| {
                monitors.iter().find(|m| {
                    let [x, y, w, h] = m.monitor;
                    s.intersects(x, y, w, h)
                })
            })
        })
        .cloned()?;
    Some(source_from_wallpaper(wall))
}

/// Builds a `SourceKind::Screen` capture descriptor anchored strictly to physical monitor `[x, y, w, h]`.
pub fn screen_source_for_monitor(mon: [i32; 4]) -> Option<Source> {
    let [x, y, w, h] = mon;
    (w > 0 && h > 0).then(|| Source {
        kind: SourceKind::Screen,
        id: format!("screen:{x}:{y}:{w}:{h}"),
        x,
        y,
        w,
        h,
        client: [x, y, w, h],
        win_rect: [x, y, w, h],
        wallpaper: None,
    })
}

pub fn screen_source(surfaces: &[Surface]) -> Option<Source> {
    let mon = monitor_rect_for_surfaces(surfaces)?;
    screen_source_for_monitor(mon)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_and_wallpaper_sources_resolve_primary_monitor() {
        let surface = Surface {
            x: 100,
            y: 100,
            w: 400,
            h: 300,
            r: 12,
        };
        let screen = screen_source(&[surface]).expect("primary monitor screen source");
        assert_eq!(screen.kind, SourceKind::Screen);
        assert!(screen.w > 0 && screen.h > 0);
        assert!(surface.intersects(screen.x, screen.y, screen.w, screen.h));

        let wall = wallpaper_source(&[surface]).expect("wallpaper source");
        assert_eq!(wall.kind, SourceKind::Wallpaper);
        assert!(wall.w > 0 && wall.h > 0);
        assert!(wall.wallpaper.is_some());
    }
}
