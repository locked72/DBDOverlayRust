use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::POINT;
use windows::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_ABSOLUTE,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK,
    MOUSEINPUT, VK_CONTROL, VK_LBUTTON, VK_MENU, VK_SHIFT, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetPhysicalCursorPos, GetSystemMetrics, SetCursorPos, SetPhysicalCursorPos,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

/// Safe Win32 physical mouse controller inspired by AutoBloodWeb's `input_control.py`:
/// - Uses SetPhysicalCursorPos with DPI-aware SetCursorPos fallback
/// - Verifies cursor arrived via GetPhysicalCursorPos before pressing
/// - Settles 80ms so UE5 Slate registers hover before MOUSEEVENTF_LEFTDOWN
/// - Retries MOUSEEVENTF_LEFTUP on stop, cancellation, or Drop
pub struct PhysicalMouse {
    held: bool,
}

impl PhysicalMouse {
    pub fn new() -> Self {
        Self { held: false }
    }

    pub fn position() -> Option<(i32, i32)> {
        unsafe {
            let mut pt = POINT::default();
            if GetPhysicalCursorPos(&mut pt).is_ok() {
                Some((pt.x, pt.y))
            } else {
                None
            }
        }
    }

    pub fn move_to(&self, x: i32, y: i32) -> Result<(), String> {
        if self.held {
            return Err("left mouse button is still held".into());
        }
        unsafe {
            let mut ok = SetPhysicalCursorPos(x, y).is_ok();
            let arrived = |tx: i32, ty: i32| {
                Self::position().is_some_and(|(ax, ay)| (ax - tx).abs() <= 3 && (ay - ty).abs() <= 3)
            };
            if !ok || !arrived(x, y) {
                let prev = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
                ok = SetCursorPos(x, y).is_ok() || ok;
                if !prev.0.is_null() {
                    let _ = SetThreadDpiAwarenessContext(prev);
                }
            }
            if !arrived(x, y) {
                // Virtual-desktop absolute SendInput fallback for mixed Windows DPI (125%/150%+) monitors.
                let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
                let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
                let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
                let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);
                let dx = (((x - vx) as i64 * 65535) / (vw - 1).max(1) as i64).clamp(0, 65535) as i32;
                let dy = (((y - vy) as i64 * 65535) / (vh - 1).max(1) as i64).clamp(0, 65535) as i32;
                let input = INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx,
                            dy,
                            mouseData: 0,
                            dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                };
                if SendInput(&[input], std::mem::size_of::<INPUT>() as i32) == 1 {
                    ok = true;
                    for _ in 0..3 {
                        std::thread::sleep(Duration::from_millis(2));
                        if arrived(x, y) {
                            break;
                        }
                    }
                }
            }
            if !ok || !arrived(x, y) {
                return Err("SetPhysicalCursorPos failed (нужны права администратора для клика в DBD)".into());
            }
            Ok(())
        }
    }

    fn send_flag(flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS) -> Result<(), String> {
        unsafe {
            let input = INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: 0,
                        dy: 0,
                        mouseData: 0,
                        dwFlags: flags,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            };
            let sent = SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
            if sent != 1 {
                return Err("SendInput failed (запустите приложение от имени администратора)".into());
            }
            Ok(())
        }
    }

    pub fn release(&mut self) -> Result<(), String> {
        self.release_with(|| Self::send_flag(MOUSEEVENTF_LEFTUP))
    }

    fn release_with(&mut self, mut send_up: impl FnMut() -> Result<(), String>) -> Result<(), String> {
        if !self.held {
            return Ok(());
        }
        let mut result = send_up();
        for _ in 0..2 {
            if result.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(12));
            result = send_up();
        }
        result?;
        self.held = false;
        Ok(())
    }

    /// Move to `(x, y)`, verify arrival, settle, hold LMB for `hold_ms`, release cleanly.
    /// Checks `stop` and `guard()` continuously so emergency stop (F9) or Alt-Tab cancels immediately.
    pub fn hold_click<F>(
        &mut self,
        x: i32,
        y: i32,
        hold_ms: u64,
        stop: &Arc<AtomicBool>,
        guard: F,
    ) -> Result<(), String>
    where
        F: Fn() -> bool,
    {
        if stop.load(Ordering::Relaxed) || !guard() {
            return Err("cancelled".into());
        }
        self.release()?;
        self.move_to(x, y)?;

        // Verify cursor actually arrived near target (retry once for mixed-DPI cross-monitor jumps!)
        if let Some((ax, ay)) = Self::position() {
            if (ax - x).abs() > 5 || (ay - y).abs() > 5 {
                std::thread::sleep(Duration::from_millis(8));
                self.move_to(x, y)?;
                if let Some((ax2, ay2)) = Self::position() {
                    if (ax2 - x).abs() > 6 || (ay2 - y).abs() > 6 {
                        return Err(format!("cursor mismatch: expected ({x},{y}), got ({ax2},{ay2})"));
                    }
                }
            }
        }

        // Let Unreal Engine Slate observe pointer hover before clicking (45ms is plenty for UE5 Slate)
        let settle_end = Instant::now() + Duration::from_millis(16);
        while Instant::now() < settle_end {
            if stop.load(Ordering::Relaxed) || !guard() {
                return Err("cancelled".into());
            }
            std::thread::sleep(Duration::from_millis(3));
        }

        // Re-verify cursor didn't get moved by user
        if let Some((ax, ay)) = Self::position() {
            if (ax - x).abs() > 8 || (ay - y).abs() > 8 {
                return Err("user moved mouse".into());
            }
        }

        if stop.load(Ordering::Relaxed) || !guard() {
            return Err("cancelled".into());
        }
        Self::send_flag(MOUSEEVENTF_LEFTDOWN)?;
        self.held = true;
        let deadline = Instant::now() + Duration::from_millis(hold_ms);
        while Instant::now() < deadline {
            if stop.load(Ordering::Relaxed) || !guard() {
                self.release()?;
                return Err("cancelled".into());
            }
            // Continuously detect user mouse movement DURING the hold (not only before!)
            if let Some((ax, ay)) = Self::position() {
                if (ax - x).abs() > 10 || (ay - y).abs() > 10 {
                    self.release()?;
                    return Err("user moved mouse".into());
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        self.release()
    }

    /// Reactive variant of `hold_click`: releases LMB early as soon as `early_confirmed()` returns true
    /// (after a minimum `min_hold_ms` floor so UE5 registers the hold cleanly), slashing per-node time
    /// without ever skipping a node!
    pub fn hold_click_reactive<F, C>(
        &mut self,
        x: i32,
        y: i32,
        min_hold_ms: u64,
        max_hold_ms: u64,
        stop: &Arc<AtomicBool>,
        guard: F,
        mut early_confirmed: C,
    ) -> Result<bool, String>
    where
        F: Fn() -> bool,
        C: FnMut() -> bool,
    {
        if stop.load(Ordering::Relaxed) || !guard() {
            return Err("cancelled".into());
        }
        self.release()?;
        self.move_to(x, y)?;

        if let Some((ax, ay)) = Self::position() {
            if (ax - x).abs() > 5 || (ay - y).abs() > 5 {
                std::thread::sleep(Duration::from_millis(8));
                self.move_to(x, y)?;
                if let Some((ax2, ay2)) = Self::position() {
                    if (ax2 - x).abs() > 6 || (ay2 - y).abs() > 6 {
                        return Err(format!("cursor mismatch: expected ({x},{y}), got ({ax2},{ay2})"));
                    }
                }
            }
        }

        let settle_end = Instant::now() + Duration::from_millis(16);
        while Instant::now() < settle_end {
            if stop.load(Ordering::Relaxed) || !guard() {
                return Err("cancelled".into());
            }
            std::thread::sleep(Duration::from_millis(3));
        }

        if let Some((ax, ay)) = Self::position() {
            if (ax - x).abs() > 8 || (ay - y).abs() > 8 {
                return Err("user moved mouse".into());
            }
        }

        if stop.load(Ordering::Relaxed) || !guard() {
            return Err("cancelled".into());
        }
        Self::send_flag(MOUSEEVENTF_LEFTDOWN)?;
        self.held = true;
        let started = Instant::now();
        let min_at = started + Duration::from_millis(min_hold_ms);
        let deadline = started + Duration::from_millis(max_hold_ms.max(min_hold_ms));
        let mut last_probe = started;
        let mut confirmed_during_hold = false;
        while Instant::now() < deadline {
            if stop.load(Ordering::Relaxed) || !guard() {
                self.release()?;
                return Err("cancelled".into());
            }
            if let Some((ax, ay)) = Self::position() {
                if (ax - x).abs() > 10 || (ay - y).abs() > 10 {
                    self.release()?;
                    return Err("user moved mouse".into());
                }
            }
            let now = Instant::now();
            if now >= min_at && now.duration_since(last_probe) >= Duration::from_millis(12) {
                last_probe = now;
                if early_confirmed() {
                    confirmed_during_hold = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(3));
        }
        self.release()?;
        Ok(confirmed_during_hold)
    }

    #[allow(dead_code)]
    pub fn quick_click(&mut self, x: i32, y: i32, stop: &Arc<AtomicBool>) -> Result<(), String> {
        self.hold_click(x, y, 65, stop, || true)
    }
}

impl Drop for PhysicalMouse {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyCombo {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub vk: i32,
}

impl KeyCombo {
    pub fn parse(s: &str) -> Option<Self> {
        let mut ctrl = false;
        let mut alt = false;
        let mut shift = false;
        let mut vk = 0i32;
        for part in s.split('+') {
            let p = part.trim().to_ascii_uppercase();
            if p.is_empty() {
                continue;
            }
            match p.as_str() {
                "CTRL" | "CONTROL" => ctrl = true,
                "ALT" => alt = true,
                "SHIFT" => shift = true,
                _ => {
                    if vk != 0 { return None; }
                    vk = name_to_vk(&p)?;
                }
            }
        }
        if vk == 0 {
            None
        } else {
            Some(Self { ctrl, alt, shift, vk })
        }
    }

    #[allow(dead_code)]
    pub fn is_down(&self) -> bool {
        unsafe {
            let key_down = (GetAsyncKeyState(self.vk) as u16 & 0x8000) != 0;
            if !key_down {
                return false;
            }
            let c = (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
            let a = (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0;
            let s = (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;
            c == self.ctrl && a == self.alt && s == self.shift
        }
    }
}

pub fn name_to_vk(name: &str) -> Option<i32> {
    let n = name.trim().to_ascii_uppercase();
    match n.as_str() {
        "F1" => Some(0x70),
        "F2" => Some(0x71),
        "F3" => Some(0x72),
        "F4" => Some(0x73),
        "F5" => Some(0x74),
        "F6" => Some(0x75),
        "F7" => Some(0x76),
        "F8" => Some(0x77),
        "F9" => Some(0x78),
        "F10" => Some(0x79),
        "F11" => Some(0x7A),
        "F12" => Some(0x7B),
        "UP" => Some(0x26),
        "DOWN" => Some(0x28),
        "LEFT" => Some(0x25),
        "RIGHT" => Some(0x27),
        "SPACE" => Some(0x20),
        "TAB" => Some(0x09),
        "ESC" | "ESCAPE" => Some(0x1B),
        "INSERT" => Some(0x2D),
        "DELETE" | "DEL" => Some(0x2E),
        "HOME" => Some(0x24),
        "END" => Some(0x23),
        "PAGEUP" => Some(0x21),
        "PAGEDOWN" => Some(0x22),
        "NUM0" => Some(0x60),
        "NUM1" => Some(0x61),
        "NUM2" => Some(0x62),
        "NUM3" => Some(0x63),
        "NUM4" => Some(0x64),
        "NUM5" => Some(0x65),
        "NUM6" => Some(0x66),
        "NUM7" => Some(0x67),
        "NUM8" => Some(0x68),
        "NUM9" => Some(0x69),
        "MBUTTON" | "MOUSE3" | "MMB" => Some(0x04),
        "MOUSE4" | "XBUTTON1" | "X1" | "MB4" => Some(0x05),
        "MOUSE5" | "XBUTTON2" | "X2" | "MB5" => Some(0x06),
        _ => {
            if n.len() == 1 {
                let b = n.as_bytes()[0];
                if b.is_ascii_alphanumeric() {
                    return Some(b as i32);
                }
            }
            None
        }
    }
}

pub fn vk_to_name(vk: i32) -> Option<String> {
    let s = match vk {
        0x04 => "MButton",
        0x05 => "Mouse4",
        0x06 => "Mouse5",
        0x09 => "Tab",
        0x1B => "Esc",
        0x20 => "Space",
        0x21 => "PageUp",
        0x22 => "PageDown",
        0x23 => "End",
        0x24 => "Home",
        0x25 => "Left",
        0x26 => "Up",
        0x27 => "Right",
        0x28 => "Down",
        0x2D => "Insert",
        0x2E => "Delete",
        0x60 => "Num0",
        0x61 => "Num1",
        0x62 => "Num2",
        0x63 => "Num3",
        0x64 => "Num4",
        0x65 => "Num5",
        0x66 => "Num6",
        0x67 => "Num7",
        0x68 => "Num8",
        0x69 => "Num9",
        0x70 => "F1",
        0x71 => "F2",
        0x72 => "F3",
        0x73 => "F4",
        0x74 => "F5",
        0x75 => "F6",
        0x76 => "F7",
        0x77 => "F8",
        0x78 => "F9",
        0x79 => "F10",
        0x7A => "F11",
        0x7B => "F12",
        0x30..=0x39 | 0x41..=0x5A => return Some((vk as u8 as char).to_string()),
        _ => return None,
    };
    Some(s.to_string())
}

pub fn format_key_combo(ctrl: bool, alt: bool, shift: bool, vk: i32) -> Option<String> {
    let base = vk_to_name(vk)?;
    let mut parts: Vec<&str> = Vec::with_capacity(4);
    if ctrl {
        parts.push("Ctrl");
    }
    if alt {
        parts.push("Alt");
    }
    if shift {
        parts.push("Shift");
    }
    parts.push(&base);
    Some(parts.join("+"))
}

/// Checks if a recordable extra mouse button (`MButton`, `Mouse4`, `Mouse5`) is currently pressed
/// (used by the Settings click-to-record keybind capture widget).
#[cfg(not(test))]
pub fn pressed_recordable_mouse_vk() -> Option<i32> {
    for vk in [0x04_i32, 0x05_i32, 0x06_i32] {
        if is_vk_down(vk) {
            return Some(vk);
        }
    }
    None
}

pub fn is_vk_down(vk: i32) -> bool {
    unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
}

pub fn is_lmb_down() -> bool {
    is_vk_down(VK_LBUTTON.0 as i32)
}

pub fn is_rmb_down() -> bool {
    is_vk_down(0x02)
}

pub fn is_ctrl_down() -> bool {
    is_vk_down(VK_CONTROL.0 as i32)
}

pub fn is_alt_down() -> bool {
    is_vk_down(VK_MENU.0 as i32)
}

pub fn is_any_modifier_other_than_ctrl_down() -> bool {
    is_vk_down(VK_MENU.0 as i32) || is_vk_down(VK_SHIFT.0 as i32)
}

/// True when Ctrl+Z (physical VK `0x5A`, works on both EN and RU layouts) is held without Alt/Shift.
pub fn is_ctrl_z_only_down() -> bool {
    is_ctrl_down() && is_vk_down(b'Z' as i32) && !is_any_modifier_other_than_ctrl_down()
}

#[allow(dead_code)]
pub fn is_tab_down() -> bool {
    is_vk_down(VK_TAB.0 as i32)
}

/// Returns `(currently_held, pressed_since_last_poll)` using `GetAsyncKeyState` bit 15 + bit 0,
/// so quick <50ms Tab taps between engine ticks are never missed!
pub fn poll_tab_state() -> (bool, bool) {
    let raw = unsafe { GetAsyncKeyState(VK_TAB.0 as i32) as u16 };
    ((raw & 0x8000) != 0, (raw & 0x0001) != 0)
}

/// Returns `(currently_held, pressed_since_last_poll)` for Escape (`VK_ESCAPE`),
/// which opens the identical Match Details / Players scoreboard in modern DBD.
pub fn poll_escape_state() -> (bool, bool) {
    let raw = unsafe { GetAsyncKeyState(0x1B) as u16 };
    ((raw & 0x8000) != 0, (raw & 0x0001) != 0)
}

/// Edge-triggered global hotkey poller (works reliably in fullscreen games without RegisterHotKey conflicts).
/// Fixes modifier-release false triggers (e.g. releasing Ctrl before F8 in `Ctrl+F8` will NEVER fire `F8`),
/// deduplicates `GetAsyncKeyState` syscalls per unique VK, reads bit 0 (`0x0001`) so quick <16ms taps
/// between engine ticks are never dropped, and lets unmodified Emergency Stop (`bw_stop`) trigger even
/// if Shift/Ctrl/Alt happens to be held!
pub struct HotkeyPoller {
    prev_down: HashMap<String, bool>,
    prev_phys_down: HashSet<i32>,
    suppressed_vks: HashSet<i32>,
    drained_vks: HashSet<i32>,
    cached_specs: HashMap<String, String>,
    parsed: Vec<(String, KeyCombo)>,
    unique_vks: Vec<i32>,
    vk_cache: Vec<(i32, bool, bool)>,
    timer_base_vk: Option<i32>,
    timer_base_was_down: bool,
}

impl HotkeyPoller {
    pub fn new() -> Self {
        Self {
            prev_down: HashMap::new(),
            prev_phys_down: HashSet::new(),
            suppressed_vks: HashSet::new(),
            drained_vks: HashSet::new(),
            cached_specs: HashMap::new(),
            parsed: Vec::new(),
            unique_vks: Vec::new(),
            vk_cache: Vec::new(),
            timer_base_vk: None,
            timer_base_was_down: false,
        }
    }

    pub fn sync_bindings(&mut self, bindings: &HashMap<String, String>) {
        self.ensure_parsed(bindings);
    }

    fn ensure_parsed(&mut self, bindings: &HashMap<String, String>) {
        if &self.cached_specs == bindings {
            return;
        }
        self.cached_specs = bindings.clone();
        self.parsed.clear();
        for (id, spec) in bindings {
            if let Some(c) = KeyCombo::parse(spec) {
                self.parsed.push((id.clone(), c));
            }
        }
        let timer_base_vk = self.parsed.iter()
            .find(|(id, combo)| id == "t_main" && !(combo.ctrl || combo.alt || combo.shift))
            .map(|(_, combo)| combo.vk);
        if timer_base_vk != self.timer_base_vk {
            self.timer_base_vk = timer_base_vk;
            self.timer_base_was_down = false;
        }
        // Sort modified combos first so `Ctrl+F8` is always evaluated before bare `F8`!
        self.parsed.sort_by(|a, b| {
            let ma = (a.1.ctrl as u8) + (a.1.alt as u8) + (a.1.shift as u8);
            let mb = (b.1.ctrl as u8) + (b.1.alt as u8) + (b.1.shift as u8);
            mb.cmp(&ma).then_with(|| a.0.cmp(&b.0))
        });
        // Precompute deduplicated VK list so `poll` issues at most ONE `GetAsyncKeyState` per unique key.
        self.unique_vks.clear();
        for vk in [VK_CONTROL.0 as i32, VK_MENU.0 as i32, VK_SHIFT.0 as i32] {
            if !self.unique_vks.contains(&vk) {
                self.unique_vks.push(vk);
            }
        }
        for (_, combo) in &self.parsed {
            if !self.unique_vks.contains(&combo.vk) {
                self.unique_vks.push(combo.vk);
            }
        }
        // Drop drained/physical tracking for removed VKs so newly rebound hotkeys always
        // drain stale Windows bit-0 (`0x0001`) from the Settings editor on their first poll.
        self.drained_vks.retain(|vk| self.unique_vks.contains(vk));
        self.prev_phys_down.retain(|vk| self.unique_vks.contains(vk));
        self.prev_down
            .retain(|id, _| self.parsed.iter().any(|(pid, _)| pid == id));
    }

    #[allow(dead_code)]
    pub fn poll(&mut self, bindings: &HashMap<String, String>) -> Vec<String> {
        self.ensure_parsed(bindings);
        self.poll_synced()
    }

    /// Polls already-synced bindings with deduplicated `GetAsyncKeyState` calls (bit 15 + bit 0).
    pub fn poll_synced(&mut self) -> Vec<String> {
        self.poll_with_state(|vk| {
            let raw = unsafe { GetAsyncKeyState(vk) as u16 };
            ((raw & 0x8000) != 0, (raw & 0x0001) != 0)
        })
    }

    fn swf_map_ping_matches_mods(
        parsed: &[(String, KeyCombo)],
        combo: KeyCombo,
        c_down: bool,
        a_down: bool,
        s_down: bool,
    ) -> bool {
        let exact = c_down == combo.ctrl && a_down == combo.alt && s_down == combo.shift;
        if exact {
            return true;
        }
        let other_chord_matches = parsed.iter().any(|(other_id, other)| {
            other_id != "swf_map_ping"
                && other.vk == combo.vk
                && (other.ctrl || other.alt || other.shift)
                && (c_down == other.ctrl && a_down == other.alt && s_down == other.shift
                    || (other_id == "t_pause"
                        && (!other.ctrl || c_down)
                        && (!other.alt || a_down)
                        && (!other.shift || s_down)))
        });
        if other_chord_matches {
            return false;
        }
        let has_mod = combo.ctrl || combo.alt || combo.shift;
        if !has_mod {
            // Unmodified tactical map key (e.g. M / Mouse4) still works while sprinting (Shift) or crouching (Ctrl).
            !a_down
        } else {
            // Default Alt+<key> (no Shift/Ctrl) still works while sprinting (Shift).
            combo.alt && !combo.ctrl && !combo.shift && a_down && !c_down
        }
    }

    /// Returns `true` when the binding `id` is currently held down as of the latest poll
    /// (used for Crosshair Hold Mode without issuing any extra `GetAsyncKeyState` syscalls).
    /// Unmodified hold keys (e.g. `Mouse4` or `F10`) stay held while gameplay modifiers like
    /// `Shift` (sprint) or `Ctrl` (crouch) are pressed, unless an explicit modified chord
    /// sharing the same VK (e.g. `Ctrl+F10`) is currently active or suppressing that VK.
    pub fn is_binding_held(&self, id: &str) -> bool {
        let Some((_, combo)) = self.parsed.iter().find(|(pid, _)| pid == id) else {
            return false;
        };
        let is_down = |vk: i32| {
            self.vk_cache
                .iter()
                .find(|&&(k, _, _)| k == vk)
                .is_some_and(|&(_, d, _)| d)
        };
        if !is_down(combo.vk) {
            return false;
        }
        let c_down = is_down(VK_CONTROL.0 as i32);
        let a_down = is_down(VK_MENU.0 as i32);
        let s_down = is_down(VK_SHIFT.0 as i32);
        let has_mod = combo.ctrl || combo.alt || combo.shift;
        if id == "swf_map_ping" {
            if !has_mod && self.suppressed_vks.contains(&combo.vk) {
                return false;
            }
            return Self::swf_map_ping_matches_mods(&self.parsed, *combo, c_down, a_down, s_down);
        }
        let conflicting_chord = self.parsed.iter().any(|(other_id, other)| {
            other_id != id
                && other.vk == combo.vk
                && (other.ctrl || other.alt || other.shift)
                && c_down == other.ctrl
                && a_down == other.alt
                && s_down == other.shift
        });
        if has_mod {
            c_down == combo.ctrl && a_down == combo.alt && s_down == combo.shift
        } else {
            if self.suppressed_vks.contains(&combo.vk) {
                return false;
            }
            !conflicting_chord
        }
    }

    /// Returns `true` while the physical base VK of binding `id` is currently down
    /// (independent of modifiers), so Hold-mode dismissal latches until a true physical release.
    pub fn is_binding_base_vk_down(&self, id: &str) -> bool {
        let Some((_, combo)) = self.parsed.iter().find(|(pid, _)| pid == id) else {
            return false;
        };
        self.vk_cache
            .iter()
            .find(|&&(k, _, _)| k == combo.vk)
            .is_some_and(|&(_, d, _)| d)
    }

    #[cfg(test)]
    fn poll_with<F>(&mut self, mut vk_down: F) -> Vec<String>
    where
        F: FnMut(i32) -> bool,
    {
        self.poll_with_state(|vk| (vk_down(vk), false))
    }

    fn poll_with_state<F>(&mut self, mut vk_state: F) -> Vec<String>
    where
        F: FnMut(i32) -> (bool, bool),
    {
        // Query each unique VK at most once per tick (and any currently suppressed VKs if bindings changed).
        self.vk_cache.clear();
        for &vk in &self.unique_vks {
            let (down, tapped) = vk_state(vk);
            let allow_tap_bit = !self.drained_vks.insert(vk);
            self.vk_cache.push((vk, down, allow_tap_bit && tapped));
        }
        for &vk in &self.suppressed_vks {
            if !self.vk_cache.iter().any(|&(k, _, _)| k == vk) {
                let (down, tapped) = vk_state(vk);
                let allow_tap_bit = !self.drained_vks.insert(vk);
                self.vk_cache.push((vk, down, allow_tap_bit && tapped));
            }
        }
        let lookup = |cache: &[(i32, bool, bool)], vk: i32| -> (bool, bool) {
            cache
                .iter()
                .find(|&&(k, _, _)| k == vk)
                .map_or((false, false), |&(_, d, t)| (d, t))
        };

        // Release suppression for any base key that has been physically lifted.
        self.suppressed_vks.retain(|&vk| lookup(&self.vk_cache, vk).0);

        let c_down = lookup(&self.vk_cache, VK_CONTROL.0 as i32).0;
        let a_down = lookup(&self.vk_cache, VK_MENU.0 as i32).0;
        let s_down = lookup(&self.vk_cache, VK_SHIFT.0 as i32).0;
        let (timer_base_down, timer_base_tapped) = self
            .timer_base_vk
            .map_or((false, false), |vk| lookup(&self.vk_cache, vk));
        let timer_pressed =
            (timer_base_down && !self.timer_base_was_down) || (!self.timer_base_was_down && timer_base_tapped);
        self.timer_base_was_down = timer_base_down;

        let mut fired = Vec::new();
        let mut timer_key_used = false;
        let mut consumed_tap_vks: Vec<i32> = Vec::new();
        for (id, combo) in &self.parsed {
            let (key_down, key_tapped) = lookup(&self.vk_cache, combo.vk);
            let has_mod = combo.ctrl || combo.alt || combo.shift;
            if self.timer_base_vk == Some(combo.vk)
                && (id == "t_main" || id == "swf_map_ping" || has_mod)
            {
                // On this physical key, explicit chords (including `swf_map_ping`'s sprint-compatible
                // Alt+<key> match) take priority over the timer fallback so one physical press
                // dispatches at most one hotkey action.
                let exact = c_down == combo.ctrl && a_down == combo.alt && s_down == combo.shift;
                let pause_chord = id == "t_pause"
                    && (!combo.ctrl || c_down) && (!combo.alt || a_down) && (!combo.shift || s_down);
                let tac_sprint_chord = id == "swf_map_ping"
                    && Self::swf_map_ping_matches_mods(&self.parsed, *combo, c_down, a_down, s_down);
                if timer_pressed
                    && !timer_key_used
                    && (id == "t_main" || exact || pause_chord || tac_sprint_chord)
                {
                    fired.push(id.clone());
                    timer_key_used = true;
                }
                continue;
            }
            let mod_matches = if !has_mod
                && (self.suppressed_vks.contains(&combo.vk) || consumed_tap_vks.contains(&combo.vk))
            {
                // Base key was already used in an explicitly bound modified chord (e.g. Ctrl+F8 / Ctrl+F9)
                // either still held or fast-tapped on this tick — suppress bare trigger including `bw_stop`.
                false
            } else if id == "bw_stop" && !has_mod {
                // Emergency STOP (e.g. bare F9) still triggers with unbound modifiers (e.g. Shift+F9 / Alt+F9)!
                true
            } else if id == "swf_map_ping" {
                Self::swf_map_ping_matches_mods(&self.parsed, *combo, c_down, a_down, s_down)
            } else {
                c_down == combo.ctrl && a_down == combo.alt && s_down == combo.shift
            };
            let phys_was_down = self.prev_phys_down.contains(&combo.vk);
            let down = key_down && mod_matches;
            // Only honor bit-0 fast-tap when the physical key was NOT already held on the prior tick
            // (prevents Windows typematic auto-repeat bit-0 from false-firing bare keys on chord release).
            let fast_tap = !key_down && key_tapped && !phys_was_down && mod_matches;
            let was = self.prev_down.get(id).copied().unwrap_or(false);
            if was != down { self.prev_down.insert(id.clone(), down); }
            if (down && !was) || (fast_tap && !was) {
                if has_mod {
                    if down {
                        self.suppressed_vks.insert(combo.vk);
                    } else if fast_tap {
                        consumed_tap_vks.push(combo.vk);
                    }
                }
                fired.push(id.clone());
            }
        }
        self.prev_phys_down.clear();
        for &(vk, down, _) in &self.vk_cache {
            if down {
                self.prev_phys_down.insert(vk);
            }
        }
        fired
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_release_can_be_retried_without_sending_real_mouse_input() {
        let mut mouse = PhysicalMouse { held: true };
        let mut attempts = 0;
        let result = mouse.release_with(|| {
            attempts += 1;
            Err("blocked".into())
        });
        assert!(result.is_err() && mouse.held);
        assert_eq!(attempts, 3);
        mouse.release_with(|| Ok(())).unwrap();
        assert!(!mouse.held);
        mouse.release_with(|| panic!("button was already released")).unwrap();
    }

    #[test]
    fn releasing_ctrl_before_f8_does_not_false_trigger_bare_f8() {
        let mut poller = HotkeyPoller::new();
        let mut bindings = HashMap::new();
        bindings.insert("bw_start_pause".into(), "F8".into());
        bindings.insert("map_detect_now".into(), "Ctrl+F8".into());
        bindings.insert("bw_stop".into(), "F9".into());
        poller.ensure_parsed(&bindings);

        let ctrl = VK_CONTROL.0 as i32;
        let shift = VK_SHIFT.0 as i32;
        let f8 = 0x77;
        let f9 = 0x78;

        // 1. User presses Ctrl+F8 -> only map_detect_now fires
        let f1 = poller.poll_with(|vk| vk == ctrl || vk == f8);
        assert_eq!(f1, vec!["map_detect_now".to_string()]);

        // 2. User releases Ctrl 10ms BEFORE releasing F8 -> bare F8 MUST NOT fire!
        let f2 = poller.poll_with(|vk| vk == f8);
        assert!(f2.is_empty(), "Releasing Ctrl before F8 must not fire bw_start_pause: {:?}", f2);

        // 3. User lifts F8 completely, then presses bare F8 -> now bw_start_pause fires normally!
        assert!(poller.poll_with(|_| false).is_empty());
        let f3 = poller.poll_with(|vk| vk == f8);
        assert_eq!(f3, vec!["bw_start_pause".to_string()]);

        // 4. Emergency stop F9 fires even while Shift is held!
        let f4 = poller.poll_with(|vk| vk == shift || vk == f9);
        assert_eq!(f4, vec!["bw_stop".to_string()]);
    }

    #[test]
    fn timer_start_accepts_held_game_keys_and_preserves_pause_precedence() {
        let mut poller = HotkeyPoller::new();
        let bindings = HashMap::from([
            ("t_main".into(), "F5".into()),
            ("t_pause".into(), "Ctrl+F5".into()),
        ]);
        poller.ensure_parsed(&bindings);
        let f5 = name_to_vk("F5").unwrap();
        let w = name_to_vk("W").unwrap();
        let shift = VK_SHIFT.0 as i32;
        let ctrl = VK_CONTROL.0 as i32;
        let alt = VK_MENU.0 as i32;
        let mut poll = |held: &[i32]| poller.poll_with(|vk| held.contains(&vk));

        assert!(poll(&[shift, w]).is_empty());
        assert_eq!(poll(&[shift, w, f5]), ["t_main"]);
        assert!(poll(&[f5, ctrl]).is_empty());
        assert!(poll(&[w]).is_empty());
        assert_eq!(poll(&[alt, w, f5]), ["t_main"]);
        assert!(poll(&[]).is_empty());
        assert_eq!(poll(&[ctrl, shift, f5]), ["t_pause"]);
        assert!(poll(&[shift, f5]).is_empty());
        assert!(poll(&[f5]).is_empty());
        assert!(poll(&[shift]).is_empty());
        assert_eq!(poll(&[shift, f5]), ["t_main"]);
    }

    #[test]
    fn ctrl_f9_does_not_simultaneously_fire_bare_bw_stop_f9() {
        let mut poller = HotkeyPoller::new();
        let bindings = HashMap::from([
            ("bw_stop".into(), "F9".into()),
            ("tp_toggle".into(), "Ctrl+F9".into()),
        ]);
        poller.ensure_parsed(&bindings);

        let ctrl = VK_CONTROL.0 as i32;
        let shift = VK_SHIFT.0 as i32;
        let f9 = 0x78;

        // 1. Pressing Ctrl+F9 must ONLY fire `tp_toggle`, NEVER `bw_stop`!
        let f1 = poller.poll_with(|vk| vk == ctrl || vk == f9);
        assert_eq!(f1, vec!["tp_toggle".to_string()]);

        // 2. Releasing Ctrl slightly before F9 must STILL suppress bare `bw_stop`!
        let f2 = poller.poll_with(|vk| vk == f9);
        assert!(f2.is_empty(), "releasing Ctrl before F9 must not trigger bw_stop: {f2:?}");

        // 3. After full key release, bare F9 and Shift+F9 still trigger emergency `bw_stop`.
        assert!(poller.poll_with(|_| false).is_empty());
        assert_eq!(poller.poll_with(|vk| vk == f9), vec!["bw_stop".to_string()]);
        assert!(poller.poll_with(|_| false).is_empty());
        assert_eq!(poller.poll_with(|vk| vk == shift || vk == f9), vec!["bw_stop".to_string()]);
    }

    #[test]
    fn hotkey_poller_deduplicates_vks_and_catches_sub_tick_taps() {
        let mut poller = HotkeyPoller::new();
        let bindings = HashMap::from([
            ("bw_start_pause".into(), "F8".into()),
            ("map_detect_now".into(), "Ctrl+F8".into()),
            ("bw_stop".into(), "F9".into()),
            ("tp_toggle".into(), "Ctrl+F9".into()),
            ("t_main".into(), "F5".into()),
            ("t_pause".into(), "Ctrl+F5".into()),
        ]);
        poller.sync_bindings(&bindings);

        let f8 = 0x77;
        let f5 = name_to_vk("F5").unwrap();
        let mut queries: HashMap<i32, usize> = HashMap::new();

        // 1. First warmup tick MUST ignore stale pre-launch bit-0 (`tapped=true`) and query each VK at most once!
        let f0 = poller.poll_with_state(|vk| {
            *queries.entry(vk).or_insert(0) += 1;
            (false, vk == f8 || vk == f5)
        });
        assert!(f0.is_empty(), "warmup tick must ignore pre-launch bit-0 tap: {f0:?}");
        assert!(
            queries.values().all(|&count| count == 1),
            "every unique VK must be queried exactly once per tick: {queries:?}"
        );

        // 2. Subsequent sub-16ms fast tap (key already lifted -> down=false, bit-0 tapped=true) MUST fire!
        let f1 = poller.poll_with_state(|vk| (false, vk == f8));
        assert_eq!(f1, vec!["bw_start_pause".to_string()]);

        // 3. Sub-16ms timer base tap (F5) MUST also fire!
        let f2 = poller.poll_with_state(|vk| (false, vk == f5));
        assert_eq!(f2, vec!["t_main".to_string()]);

        // 4. Fast-tapping Ctrl+F9 must ONLY fire `tp_toggle` and NEVER double-fire bare `bw_stop` (F9)!
        let ctrl = VK_CONTROL.0 as i32;
        let f9 = 0x78;
        let f3 = poller.poll_with_state(|vk| (vk == ctrl, vk == f9));
        assert_eq!(f3, vec!["tp_toggle".to_string()]);

        // 5. Releasing a held Ctrl+F8 chord after typematic auto-repeat set bit-0 on F8 must NOT false-fire bare F8!
        let f4 = poller.poll_with_state(|vk| (vk == ctrl || vk == f8, false));
        assert_eq!(f4, vec!["map_detect_now".to_string()]);
        let f5_rel = poller.poll_with_state(|vk| (false, vk == f8));
        assert!(
            f5_rel.is_empty(),
            "typematic bit-0 on chord release must not false-fire bare F8: {f5_rel:?}"
        );

        // 6. Rebinding to a new key (F10) must drain stale bit-0 from Settings editor on its first poll!
        let mut rebound = bindings.clone();
        rebound.insert("bw_start_pause".into(), "F10".into());
        poller.sync_bindings(&rebound);
        let f10 = 0x79;
        let f6_rebind = poller.poll_with_state(|vk| (false, vk == f10));
        assert!(
            f6_rebind.is_empty(),
            "newly rebound key must drain stale bit-0 on first tick: {f6_rebind:?}"
        );
        let f7_tap = poller.poll_with_state(|vk| (false, vk == f10));
        assert_eq!(f7_tap, vec!["bw_start_pause".to_string()]);
    }

    #[test]
    fn hold_binding_survives_gameplay_modifiers_while_respecting_explicit_chords() {
        let mut poller = HotkeyPoller::new();
        let bindings = HashMap::from([
            ("c_toggle".into(), "Mouse4".into()),
            ("bw_preview".into(), "Ctrl+F10".into()),
        ]);
        poller.sync_bindings(&bindings);

        let m4 = name_to_vk("Mouse4").unwrap();
        let shift = VK_SHIFT.0 as i32;
        let ctrl = VK_CONTROL.0 as i32;

        // Holding Mouse4 alone -> held
        let _ = poller.poll_with(|vk| vk == m4);
        assert!(poller.is_binding_held("c_toggle"), "bare Mouse4 must report held");

        // Holding Shift (sprinting in DBD) + Mouse4 -> MUST stay held!
        let _ = poller.poll_with(|vk| vk == m4 || vk == shift);
        assert!(
            poller.is_binding_held("c_toggle"),
            "Mouse4 Hold crosshair must stay held while sprinting (Shift) in DBD"
        );

        // Holding Ctrl (crouching in DBD) + Mouse4 -> MUST stay held!
        let _ = poller.poll_with(|vk| vk == m4 || vk == ctrl);
        assert!(
            poller.is_binding_held("c_toggle"),
            "Mouse4 Hold crosshair must stay held while crouching (Ctrl) in DBD"
        );

        // Releasing Mouse4 -> not held
        let _ = poller.poll_with(|vk| vk == shift);
        assert!(!poller.is_binding_held("c_toggle"));

        // Now bind c_toggle = F10 alongside explicit Ctrl+F10 (bw_preview):
        // Shift+F10 must hold c_toggle, whereas Ctrl+F10 must NOT hold bare F10!
        let bindings2 = HashMap::from([
            ("c_toggle".into(), "F10".into()),
            ("bw_preview".into(), "Ctrl+F10".into()),
        ]);
        poller.sync_bindings(&bindings2);
        let f10 = name_to_vk("F10").unwrap();
        let _ = poller.poll_with(|vk| vk == f10 || vk == shift);
        assert!(
            poller.is_binding_held("c_toggle"),
            "Shift+F10 (unbound modifier) must hold bare F10 crosshair"
        );
        let _ = poller.poll_with(|_| false);
        let _ = poller.poll_with(|vk| vk == f10 || vk == ctrl);
        assert!(
            !poller.is_binding_held("c_toggle"),
            "explicit Ctrl+F10 chord must suppress bare F10 hold state"
        );
    }

    #[test]
    fn swf_map_ping_hotkey_tolerates_sprint_crouch_in_toggle_and_hold_modes() {
        let mut poller = HotkeyPoller::new();
        let bindings = HashMap::from([("swf_map_ping".into(), "Alt+M".into())]);
        poller.sync_bindings(&bindings);

        let key_m = name_to_vk("M").unwrap();
        let alt = VK_MENU.0 as i32;
        let shift = VK_SHIFT.0 as i32;
        let ctrl = VK_CONTROL.0 as i32;

        // Warmup poll
        assert!(poller.poll_with(|_| false).is_empty());

        // Pressing Alt+M while holding Shift (sprinting in DBD!) must trigger Toggle AND report held for Hold mode!
        let fired = poller.poll_with(|vk| vk == alt || vk == key_m || vk == shift);
        assert_eq!(fired, vec!["swf_map_ping".to_string()]);
        assert!(poller.is_binding_held("swf_map_ping"));

        // Releasing M immediately stops Hold state even while Shift+Alt remain pressed.
        let _ = poller.poll_with(|vk| vk == alt || vk == shift);
        assert!(!poller.is_binding_held("swf_map_ping"));

        // Rebinding to bare Mouse4 tolerates both Shift (sprint) and Ctrl (crouch),
        // while rejecting Alt+Mouse4 consistently with poll_with and tactical_window Hold check.
        let bindings_m4 = HashMap::from([("swf_map_ping".into(), "Mouse4".into())]);
        poller.sync_bindings(&bindings_m4);
        let m4 = name_to_vk("Mouse4").unwrap();
        assert!(poller.poll_with(|_| false).is_empty());
        let fired_m4 = poller.poll_with(|vk| vk == m4 || vk == shift || vk == ctrl);
        assert_eq!(fired_m4, vec!["swf_map_ping".to_string()]);
        assert!(poller.is_binding_held("swf_map_ping"));

        assert!(poller.poll_with(|_| false).is_empty());
        let alt_m4 = poller.poll_with(|vk| vk == m4 || vk == alt);
        assert!(alt_m4.is_empty());
        assert!(
            !poller.is_binding_held("swf_map_ping"),
            "Alt + unmodified swf_map_ping must NOT report held (prevents Hold-mode open/abort loop)"
        );
    }

    #[test]
    fn shift_alt_f5_tactical_bind_does_not_trigger_1v1_timer_fallback() {
        // Reproduces Astra #6: 1v1 timer uses default F5 + Ctrl+F5 while tactical map is rebound
        // to Alt+F5. Pressing Shift+Alt+F5 (sprinting in DBD) must fire ONLY `swf_map_ping`,
        // never falling back to `t_main`!
        let mut poller = HotkeyPoller::new();
        let bindings = HashMap::from([
            ("t_main".into(), "F5".into()),
            ("t_pause".into(), "Ctrl+F5".into()),
            ("swf_map_ping".into(), "Alt+F5".into()),
        ]);
        poller.sync_bindings(&bindings);

        let f5 = name_to_vk("F5").unwrap();
        let alt = VK_MENU.0 as i32;
        let shift = VK_SHIFT.0 as i32;
        let ctrl = VK_CONTROL.0 as i32;

        // Warmup poll
        assert!(poller.poll_with(|_| false).is_empty());

        // 1. Shift+Alt+F5 -> ONLY swf_map_ping (never t_main!)
        let fired = poller.poll_with(|vk| vk == shift || vk == alt || vk == f5);
        assert_eq!(fired, vec!["swf_map_ping".to_string()]);
        assert!(poller.is_binding_held("swf_map_ping"));

        assert!(poller.poll_with(|_| false).is_empty());

        // 2. Exact Alt+F5 -> ONLY swf_map_ping
        let fired_alt = poller.poll_with(|vk| vk == alt || vk == f5);
        assert_eq!(fired_alt, vec!["swf_map_ping".to_string()]);

        assert!(poller.poll_with(|_| false).is_empty());

        // 3. Shift+Ctrl+F5 -> ONLY t_pause (never swf_map_ping or t_main)
        let fired_pause = poller.poll_with(|vk| vk == shift || vk == ctrl || vk == f5);
        assert_eq!(fired_pause, vec!["t_pause".to_string()]);

        assert!(poller.poll_with(|_| false).is_empty());

        // 4. Bare F5 or Shift+F5 -> ONLY t_main
        let fired_main = poller.poll_with(|vk| vk == shift || vk == f5);
        assert_eq!(fired_main, vec!["t_main".to_string()]);

        assert!(poller.poll_with(|_| false).is_empty());

        // 5. Explicit Shift+Alt+F5 bound to another action (`t_pause`) takes precedence over sprint fallback!
        let mut bindings_explicit = bindings.clone();
        bindings_explicit.insert("t_pause".into(), "Shift+Alt+F5".into());
        poller.sync_bindings(&bindings_explicit);
        assert!(poller.poll_with(|_| false).is_empty());
        let fired_exp = poller.poll_with(|vk| vk == shift || vk == alt || vk == f5);
        assert_eq!(fired_exp, vec!["t_pause".to_string()]);

        // 6. Unmodified `swf_map_ping = F5` sharing physical key with `t_main = F5` must STILL
        //    dispatch at most ONE action per physical press (never both `swf_map_ping` and `t_main`!).
        let bindings_same_bare = HashMap::from([
            ("t_main".into(), "F5".into()),
            ("t_pause".into(), "Ctrl+F5".into()),
            ("swf_map_ping".into(), "F5".into()),
        ]);
        poller.sync_bindings(&bindings_same_bare);
        assert!(poller.poll_with(|_| false).is_empty());
        let fired_same = poller.poll_with(|vk| vk == shift || vk == f5);
        assert_eq!(
            fired_same.len(),
            1,
            "one physical press must dispatch at most one hotkey action (got {fired_same:?})"
        );
    }
}
