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
        let settle_end = Instant::now() + Duration::from_millis(24);
        while Instant::now() < settle_end {
            if stop.load(Ordering::Relaxed) || !guard() {
                return Err("cancelled".into());
            }
            std::thread::sleep(Duration::from_millis(4));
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

        let settle_end = Instant::now() + Duration::from_millis(24);
        while Instant::now() < settle_end {
            if stop.load(Ordering::Relaxed) || !guard() {
                return Err("cancelled".into());
            }
            std::thread::sleep(Duration::from_millis(4));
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
            if now >= min_at && now.duration_since(last_probe) >= Duration::from_millis(16) {
                last_probe = now;
                if early_confirmed() {
                    confirmed_during_hold = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(4));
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

pub fn is_vk_down(vk: i32) -> bool {
    unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
}

pub fn is_lmb_down() -> bool {
    is_vk_down(VK_LBUTTON.0 as i32)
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

/// Edge-triggered global hotkey poller (works reliably in fullscreen games without RegisterHotKey conflicts).
/// Fixes modifier-release false triggers (e.g. releasing Ctrl before F8 in `Ctrl+F8` will NEVER fire `F8`),
/// and lets unmodified Emergency Stop (`bw_stop`) trigger even if Shift/Ctrl/Alt happens to be held!
pub struct HotkeyPoller {
    prev_down: HashMap<String, bool>,
    suppressed_vks: HashSet<i32>,
    cached_specs: HashMap<String, String>,
    parsed: Vec<(String, KeyCombo)>,
    timer_base_vk: Option<i32>,
    timer_base_was_down: bool,
}

impl HotkeyPoller {
    pub fn new() -> Self {
        Self {
            prev_down: HashMap::new(),
            suppressed_vks: HashSet::new(),
            cached_specs: HashMap::new(),
            parsed: Vec::new(),
            timer_base_vk: None,
            timer_base_was_down: false,
        }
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
    }

    pub fn poll(&mut self, bindings: &HashMap<String, String>) -> Vec<String> {
        self.ensure_parsed(bindings);
        self.poll_with(is_vk_down)
    }

    fn poll_with<F>(&mut self, mut vk_down: F) -> Vec<String>
    where
        F: FnMut(i32) -> bool,
    {
        // Release suppression for any base key that has been physically lifted
        self.suppressed_vks.retain(|&vk| vk_down(vk));

        let c_down = vk_down(VK_CONTROL.0 as i32);
        let a_down = vk_down(VK_MENU.0 as i32);
        let s_down = vk_down(VK_SHIFT.0 as i32);
        let timer_base_down = self.timer_base_vk.is_some_and(&mut vk_down);
        let timer_pressed = timer_base_down && !self.timer_base_was_down;
        self.timer_base_was_down = timer_base_down;

        let mut fired = Vec::new();
        let mut timer_key_used = false;
        for (id, combo) in &self.parsed {
            let key_down = vk_down(combo.vk);
            let has_mod = combo.ctrl || combo.alt || combo.shift;
            if self.timer_base_vk == Some(combo.vk) && (id == "t_main" || has_mod) {
                // On this physical key, explicit chords take priority over the
                // timer fallback. Modifier changes while held must not fire it again.
                let exact = c_down == combo.ctrl && a_down == combo.alt && s_down == combo.shift;
                let pause_chord = id == "t_pause"
                    && (!combo.ctrl || c_down) && (!combo.alt || a_down) && (!combo.shift || s_down);
                if timer_pressed && !timer_key_used && (id == "t_main" || exact || pause_chord) {
                    fired.push(id.clone());
                    timer_key_used = true;
                }
                continue;
            }
            let down = if !key_down {
                false
            } else if !has_mod && self.suppressed_vks.contains(&combo.vk) {
                // Base key was already used in an explicitly bound modified chord (e.g. Ctrl+F8 / Ctrl+F9)
                // and hasn't been released yet — suppress bare trigger including bare `bw_stop` (`F9`).
                false
            } else if id == "bw_stop" && !has_mod {
                // Emergency STOP (e.g. bare F9) still triggers with unbound modifiers (e.g. Shift+F9 / Alt+F9)!
                true
            } else {
                c_down == combo.ctrl && a_down == combo.alt && s_down == combo.shift
            };
            let was = self.prev_down.get(id).copied().unwrap_or(false);
            if was != down { self.prev_down.insert(id.clone(), down); }
            if down && !was {
                if has_mod {
                    self.suppressed_vks.insert(combo.vk);
                }
                fired.push(id.clone());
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
}
