use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;
use std::sync::OnceLock;

use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE};

use crate::capture::{active_dbd_shipping_exe_path, is_dbd_shipping_process_name};

// Win64 predefined HKEY constants (sign-extended 32-bit values matching <winreg.h>)
const HKEY_CURRENT_USER: isize = (0x8000_0001_u32 as i32) as isize;
const HKEY_LOCAL_MACHINE: isize = (0x8000_0002_u32 as i32) as isize;
const KEY_READ: u32 = 0x20019;
#[cfg(not(test))]
const KEY_SET_VALUE: u32 = 0x0002;
const KEY_WOW64_64KEY: u32 = 0x0100;
const REG_SZ: u32 = 1;
const REG_DWORD: u32 = 4;
const ERROR_SUCCESS: u32 = 0;
const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_MORE_DATA: u32 = 234;
const ERROR_NO_MORE_ITEMS: u32 = 259;

const APPCOMPAT_LAYERS_SUBKEY: &str =
    "Software\\Microsoft\\Windows NT\\CurrentVersion\\AppCompatFlags\\Layers";
const GAME_CONFIG_STORE_SUBKEY: &str = "System\\GameConfigStore";
const DISABLE_FSO_TOKEN: &str = "DISABLEDXMAXIMIZEDWINDOWEDMODE";

#[link(name = "advapi32")]
extern "system" {
    fn RegOpenKeyExW(
        hkey: isize,
        subkey: *const u16,
        options: u32,
        sam: u32,
        result: *mut isize,
    ) -> u32;
    fn RegEnumValueW(
        hkey: isize,
        index: u32,
        value_name: *mut u16,
        value_name_len: *mut u32,
        reserved: *mut u32,
        reg_type: *mut u32,
        data: *mut u8,
        data_len: *mut u32,
    ) -> u32;
    fn RegQueryValueExW(
        hkey: isize,
        value_name: *const u16,
        reserved: *mut u32,
        reg_type: *mut u32,
        data: *mut u8,
        data_len: *mut u32,
    ) -> u32;
    #[cfg(not(test))]
    fn RegSetValueExW(
        hkey: isize,
        value_name: *const u16,
        reserved: u32,
        reg_type: u32,
        data: *const u8,
        data_len: u32,
    ) -> u32;
    #[cfg(not(test))]
    fn RegDeleteValueW(hkey: isize, value_name: *const u16) -> u32;
    fn RegCloseKey(hkey: isize) -> u32;
}

struct RegKeyGuard(isize);
impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }
}

fn to_wide_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Opens a registry key, distinguishing `Ok(None)` (key absent) from `Err(win32_code)` (access denied / OS error).
fn open_reg_key(root: isize, subkey: &str, sam: u32) -> Result<Option<RegKeyGuard>, u32> {
    let sub_w = to_wide_nul(subkey);
    let mut handle = 0isize;
    let status = unsafe { RegOpenKeyExW(root, sub_w.as_ptr(), 0, sam, &mut handle) };
    if status == ERROR_SUCCESS && handle != 0 {
        Ok(Some(RegKeyGuard(handle)))
    } else if status == ERROR_FILE_NOT_FOUND {
        Ok(None)
    } else {
        Err(status)
    }
}

fn query_reg_dword(key: &RegKeyGuard, name: &str) -> Option<u32> {
    let name_w = to_wide_nul(name);
    let mut reg_type = 0u32;
    let mut val = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegQueryValueExW(
            key.0,
            name_w.as_ptr(),
            std::ptr::null_mut(),
            &mut reg_type,
            (&mut val as *mut u32).cast(),
            &mut size,
        )
    };
    (status == ERROR_SUCCESS && reg_type == REG_DWORD && size == 4).then_some(val)
}

#[cfg(not(test))]
fn set_reg_dword(key: &RegKeyGuard, name: &str, val: u32) -> Result<(), u32> {
    let name_w = to_wide_nul(name);
    let status = unsafe {
        RegSetValueExW(
            key.0,
            name_w.as_ptr(),
            0,
            REG_DWORD,
            (&val as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(status)
    }
}

/// Privacy-safe summary of Windows Fullscreen Optimizations (FSO) registry configuration.
/// Never stores or exposes raw executable paths or user folder names.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FsoProbe {
    /// Per-app `DISABLEDXMAXIMIZEDWINDOWEDMODE` flag set for an existing DBD exe in HKCU (auto-repairable).
    pub hkcu_dbd_fso_disabled: bool,
    /// Per-app `DISABLEDXMAXIMIZEDWINDOWEDMODE` flag set for an existing DBD exe in HKLM (requires manual/admin fix).
    pub hklm_dbd_fso_disabled: bool,
    /// System-wide FSO disabled in `HKCU\System\GameConfigStore` (`GameDVR_FSEBehaviorMode == 2`, etc.).
    pub global_fso_disabled: bool,
    /// Raw `GameDVR_FSEBehaviorMode` value when present.
    pub fse_behavior_mode: Option<u32>,
    /// True if at least one FSO registry hive could not be queried (access denied / OS error).
    pub read_error: bool,
}

impl FsoProbe {
    pub fn any_fso_disabled(self) -> bool {
        self.hkcu_dbd_fso_disabled || self.hklm_dbd_fso_disabled || self.global_fso_disabled
    }
}

/// Pure helper: checks whether an `AppCompatFlags\Layers` string disables Windows Fullscreen Optimizations.
pub fn has_disable_fso_token(flags: &str) -> bool {
    flags
        .split_whitespace()
        .any(|tok| tok.eq_ignore_ascii_case(DISABLE_FSO_TOKEN))
}

/// Pure helper: removes ONLY `DISABLEDXMAXIMIZEDWINDOWEDMODE` from a Layers string while preserving
/// every other compatibility token (e.g. `HIGHDPIAWARE`, `RUNASADMIN`). Returns `None` if no real
/// tokens remain (caller should delete the registry value cleanly).
pub fn strip_disable_fso_token(flags: &str) -> Option<String> {
    let mut kept: Vec<&str> = flags
        .split_whitespace()
        .filter(|tok| !tok.eq_ignore_ascii_case(DISABLE_FSO_TOKEN))
        .collect();
    if kept.is_empty() || (kept.len() == 1 && kept[0] == "~") {
        return None;
    }
    if kept[0] == "~" && kept.len() > 1 {
        return Some(kept.join(" "));
    }
    kept.retain(|&t| t != "~");
    (!kept.is_empty()).then(|| kept.join(" "))
}

/// Pure helper: classifies `HKCU\System\GameConfigStore` FSO DWORD values.
pub fn is_global_fso_disabled(
    fse_behavior_mode: Option<u32>,
    fse_behavior: Option<u32>,
    honor_user_fse: Option<u32>,
    dxgi_honor_fse: Option<u32>,
) -> bool {
    fse_behavior_mode == Some(2)
        || (honor_user_fse == Some(1) && (dxgi_honor_fse == Some(1) || fse_behavior == Some(2)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegRepairOp {
    ReadDbdLayers,
    OpenDbdLayersWrite,
    MissingDbdLayersKey,
    WriteDbdLayers,
    OpenGlobalFsoWrite,
    MissingGlobalFsoKey,
    WriteGlobalFso,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegRepairError {
    pub op: RegRepairOp,
    pub win32_code: u32,
}

impl RegRepairError {
    pub fn format(self, lang: crate::config::UiLang) -> String {
        let code = self.win32_code;
        match self.op {
            RegRepairOp::ReadDbdLayers => if lang.is_en() {
                format!("Could not read HKCU AppCompatFlags\\Layers (Win32 code {code}).")
            } else {
                format!("Не удалось прочитать HKCU AppCompatFlags\\Layers (код {code}).")
            },
            RegRepairOp::OpenDbdLayersWrite => if lang.is_en() {
                format!("Write access denied for HKCU AppCompatFlags\\Layers (Win32 code {code}).")
            } else {
                format!("Нет доступа на запись в HKCU AppCompatFlags\\Layers (код {code}).")
            },
            RegRepairOp::MissingDbdLayersKey => lang
                .t(
                    "Ветка HKCU AppCompatFlags\\Layers не найдена.",
                    "HKCU AppCompatFlags\\Layers key was not found.",
                )
                .to_owned(),
            RegRepairOp::WriteDbdLayers => if lang.is_en() {
                format!("Failed to update Windows compatibility flag (Win32 code {code}).")
            } else {
                format!("Ошибка записи реестра Windows (код {code}).")
            },
            RegRepairOp::OpenGlobalFsoWrite => if lang.is_en() {
                format!("Write access denied for HKCU\\System\\GameConfigStore (Win32 code {code}).")
            } else {
                format!("Нет доступа на запись в HKCU\\System\\GameConfigStore (код {code}).")
            },
            RegRepairOp::MissingGlobalFsoKey => lang
                .t(
                    "Ветка HKCU\\System\\GameConfigStore не найдена.",
                    "HKCU\\System\\GameConfigStore key was not found.",
                )
                .to_owned(),
            RegRepairOp::WriteGlobalFso => if lang.is_en() {
                format!("Failed to update Windows GameConfigStore (Win32 code {code}).")
            } else {
                format!("Ошибка записи GameConfigStore (код {code}).")
            },
        }
    }
}

/// Matches ONLY actual Dead by Daylight **Shipping** executables (Steam, EGS, Game Pass) —
/// explicitly excluding the EAC launcher (`DeadByDaylight.exe`) so a launcher compatibility flag
/// never triggers a false FSO error or gets mutated unnecessarily.
fn is_dbd_layer_value_name(name: &str) -> bool {
    let base = name.rsplit(['\\', '/']).next().unwrap_or(name);
    is_dbd_shipping_process_name(base)
}

/// Filters out obsolete `AppCompatFlags\Layers` entries pointing to uninstalled/deleted DBD paths.
fn layer_entry_targets_existing_exe(name: &str) -> bool {
    if name.contains('\\') || name.contains('/') {
        Path::new(name).is_file()
    } else {
        true
    }
}

/// Pure helper: when the active running Shipping DBD executable path is known, scopes FSO checks
/// and HKCU repairs strictly to that active installation (plus any bare filename entry matching
/// its basename), preventing a secondary/unused Steam or EGS installation from causing false
/// errors or getting edited. When DBD is not running (or EAC blocks path lookup), falls back to
/// all existing Shipping DBD entries.
pub fn filter_dbd_fso_entries(
    entries: Vec<(String, String)>,
    active_shipping_exe: Option<&str>,
) -> Vec<(String, String)> {
    let active_norm = active_shipping_exe.map(|p| p.trim().replace('/', "\\").to_ascii_lowercase());
    let active_base = active_norm
        .as_deref()
        .and_then(|p| p.rsplit('\\').next())
        .filter(|b| !b.is_empty());
    entries
        .into_iter()
        .filter(|(name, val)| {
            if !is_dbd_layer_value_name(name) || !has_disable_fso_token(val) {
                return false;
            }
            if let Some(ref active_p) = active_norm {
                let norm = name.trim().replace('/', "\\").to_ascii_lowercase();
                if active_p.contains('\\') {
                    if norm.contains('\\') {
                        norm == *active_p
                    } else {
                        active_base.is_some_and(|b| norm == b)
                    }
                } else {
                    // EAC fallback: only base Shipping executable filename is readable via ToolHelp32
                    // (e.g. Steam vs EGS vs WinGDK) — restrict strictly to matching distribution exe!
                    let entry_base = norm.rsplit('\\').next().unwrap_or(norm.as_str());
                    entry_base == active_p.as_str()
                }
            } else {
                true
            }
        })
        .collect()
}

fn enumerate_dbd_fso_entries(root: isize) -> Result<Vec<(String, String)>, u32> {
    let Some(key) = open_reg_key(root, APPCOMPAT_LAYERS_SUBKEY, KEY_READ | KEY_WOW64_64KEY)? else {
        return Ok(Vec::new());
    };
    let mut matches = Vec::new();
    let mut index = 0u32;
    let mut name_buf = vec![0u16; 1024];
    let mut data_buf = vec![0u8; 2048];
    loop {
        let mut name_len = name_buf.len() as u32;
        let mut reg_type = 0u32;
        let mut data_len = data_buf.len() as u32;
        let status = unsafe {
            RegEnumValueW(
                key.0,
                index,
                name_buf.as_mut_ptr(),
                &mut name_len,
                std::ptr::null_mut(),
                &mut reg_type,
                data_buf.as_mut_ptr(),
                &mut data_len,
            )
        };
        if status == ERROR_NO_MORE_ITEMS {
            break;
        }
        if status == ERROR_MORE_DATA {
            let need_name = (name_len as usize).saturating_add(1).max(name_buf.len() * 2);
            let need_data = (data_len as usize).saturating_add(2).max(data_buf.len() * 2);
            if need_name <= 32_768 && need_data <= 65_536 {
                name_buf.resize(need_name, 0);
                data_buf.resize(need_data, 0);
                continue;
            }
            index = index.saturating_add(1);
            continue;
        }
        index = index.saturating_add(1);
        if status != ERROR_SUCCESS || reg_type != REG_SZ {
            if index > 4096 {
                break;
            }
            continue;
        }
        let name = OsString::from_wide(&name_buf[..name_len as usize])
            .to_string_lossy()
            .into_owned();
        if !is_dbd_layer_value_name(&name) || !layer_entry_targets_existing_exe(&name) {
            continue;
        }
        let u16_count = (data_len as usize) / 2;
        let wide: Vec<u16> = data_buf[..u16_count * 2]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&w| w != 0)
            .collect();
        let val = OsString::from_wide(&wide).to_string_lossy().into_owned();
        if has_disable_fso_token(&val) {
            matches.push((name, val));
        }
    }
    let active_exe = active_dbd_shipping_exe_path();
    Ok(filter_dbd_fso_entries(matches, active_exe.as_deref()))
}

/// Read-only inspection of Windows Fullscreen Optimizations flags affecting Dead by Daylight.
pub fn probe_fso_settings() -> FsoProbe {
    let mut read_error = false;
    let hkcu_dbd_fso_disabled = match enumerate_dbd_fso_entries(HKEY_CURRENT_USER) {
        Ok(list) => !list.is_empty(),
        Err(_) => {
            read_error = true;
            false
        }
    };
    let hklm_dbd_fso_disabled = match enumerate_dbd_fso_entries(HKEY_LOCAL_MACHINE) {
        Ok(list) => !list.is_empty(),
        Err(_) => {
            read_error = true;
            false
        }
    };
    let (fse_behavior_mode, fse_behavior, honor_user, dxgi_honor) =
        match open_reg_key(HKEY_CURRENT_USER, GAME_CONFIG_STORE_SUBKEY, KEY_READ) {
            Ok(Some(key)) => (
                query_reg_dword(&key, "GameDVR_FSEBehaviorMode"),
                query_reg_dword(&key, "GameDVR_FSEBehavior"),
                query_reg_dword(&key, "GameDVR_HonorUserFSEBehaviorMode"),
                query_reg_dword(&key, "GameDVR_DXGIHonorFSEWindowsCompatible"),
            ),
            Ok(None) => (None, None, None, None),
            Err(_) => {
                read_error = true;
                (None, None, None, None)
            }
        };
    let global_fso_disabled =
        is_global_fso_disabled(fse_behavior_mode, fse_behavior, honor_user, dxgi_honor);
    FsoProbe {
        hkcu_dbd_fso_disabled,
        hklm_dbd_fso_disabled,
        global_fso_disabled,
        fse_behavior_mode,
        read_error,
    }
}

/// Scoped user-initiated HKCU repair strictly for existing Dead by Daylight `AppCompatFlags\Layers`
/// entries: removes ONLY `DISABLEDXMAXIMIZEDWINDOWEDMODE` while preserving all other compatibility
/// flags and NEVER touching global `GameConfigStore` or HKLM.
pub fn repair_hkcu_dbd_fso() -> Result<usize, RegRepairError> {
    #[cfg(test)]
    {
        return Ok(0);
    }
    #[cfg(not(test))]
    {
        let entries = enumerate_dbd_fso_entries(HKEY_CURRENT_USER).map_err(|s| RegRepairError {
            op: RegRepairOp::ReadDbdLayers,
            win32_code: s,
        })?;
        if entries.is_empty() {
            return Ok(0);
        }
        let key = open_reg_key(
            HKEY_CURRENT_USER,
            APPCOMPAT_LAYERS_SUBKEY,
            KEY_READ | KEY_SET_VALUE | KEY_WOW64_64KEY,
        )
        .map_err(|s| RegRepairError {
            op: RegRepairOp::OpenDbdLayersWrite,
            win32_code: s,
        })?
        .ok_or(RegRepairError {
            op: RegRepairOp::MissingDbdLayersKey,
            win32_code: ERROR_FILE_NOT_FOUND,
        })?;
        let mut fixed = 0usize;
        for (name, val) in entries {
            let name_w = to_wide_nul(&name);
            let status = if let Some(updated) = strip_disable_fso_token(&val) {
                let wide = to_wide_nul(&updated);
                let bytes: Vec<u8> = wide.iter().flat_map(|w| w.to_le_bytes()).collect();
                unsafe {
                    RegSetValueExW(
                        key.0,
                        name_w.as_ptr(),
                        0,
                        REG_SZ,
                        bytes.as_ptr(),
                        bytes.len() as u32,
                    )
                }
            } else {
                unsafe { RegDeleteValueW(key.0, name_w.as_ptr()) }
            };
            if status != ERROR_SUCCESS {
                return Err(RegRepairError {
                    op: RegRepairOp::WriteDbdLayers,
                    win32_code: status,
                });
            }
            fixed += 1;
        }
        Ok(fixed)
    }
}

/// Explicit user-initiated repair for Windows-wide `HKCU\System\GameConfigStore` FSO keys
/// (separate from DBD-only repair so global settings are never modified implicitly; only resets
/// existing FSO-disable DWORDs without creating missing keys).
pub fn repair_global_fso_store() -> Result<usize, RegRepairError> {
    #[cfg(test)]
    {
        return Ok(0);
    }
    #[cfg(not(test))]
    {
        let key = open_reg_key(
            HKEY_CURRENT_USER,
            GAME_CONFIG_STORE_SUBKEY,
            KEY_READ | KEY_SET_VALUE,
        )
        .map_err(|s| RegRepairError {
            op: RegRepairOp::OpenGlobalFsoWrite,
            win32_code: s,
        })?
        .ok_or(RegRepairError {
            op: RegRepairOp::MissingGlobalFsoKey,
            win32_code: ERROR_FILE_NOT_FOUND,
        })?;
        let fse_mode = query_reg_dword(&key, "GameDVR_FSEBehaviorMode");
        let fse_beh = query_reg_dword(&key, "GameDVR_FSEBehavior");
        let honor = query_reg_dword(&key, "GameDVR_HonorUserFSEBehaviorMode");
        let dxgi = query_reg_dword(&key, "GameDVR_DXGIHonorFSEWindowsCompatible");
        if !is_global_fso_disabled(fse_mode, fse_beh, honor, dxgi) {
            return Ok(0);
        }
        let mut fixed = 0usize;
        if fse_mode == Some(2) {
            set_reg_dword(&key, "GameDVR_FSEBehaviorMode", 0).map_err(|s| RegRepairError {
                op: RegRepairOp::WriteGlobalFso,
                win32_code: s,
            })?;
            fixed += 1;
        }
        if fse_beh == Some(2) {
            set_reg_dword(&key, "GameDVR_FSEBehavior", 0).map_err(|s| RegRepairError {
                op: RegRepairOp::WriteGlobalFso,
                win32_code: s,
            })?;
            fixed += 1;
        }
        if dxgi == Some(1) {
            set_reg_dword(&key, "GameDVR_DXGIHonorFSEWindowsCompatible", 0).map_err(|s| {
                RegRepairError {
                    op: RegRepairOp::WriteGlobalFso,
                    win32_code: s,
                }
            })?;
            fixed += 1;
        }
        if fixed > 0 && honor == Some(1) {
            set_reg_dword(&key, "GameDVR_HonorUserFSEBehaviorMode", 0).map_err(|s| {
                RegRepairError {
                    op: RegRepairOp::WriteGlobalFso,
                    win32_code: s,
                }
            })?;
            fixed += 1;
        }
        Ok(fixed)
    }
}

/// Privacy-safe static hardware & OS summary (cached once at first Diagnostics check).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemEnvSummary {
    pub windows_build: u32,
    pub gpu_adapter: String,
    pub app_elevated: bool,
}

pub fn probe_gpu_adapter_name() -> String {
    static GPU: OnceLock<String> = OnceLock::new();
    GPU.get_or_init(|| unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return "Unknown GPU".to_owned();
        };
        let mut idx = 0u32;
        while let Ok(adapter) = factory.EnumAdapters1(idx) {
            idx += 1;
            if let Ok(desc) = adapter.GetDesc1() {
                if (desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32)) != 0 {
                    continue;
                }
                let len = desc
                    .Description
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(desc.Description.len());
                let name = OsString::from_wide(&desc.Description[..len])
                    .to_string_lossy()
                    .trim()
                    .to_owned();
                if !name.is_empty() {
                    return name;
                }
            }
        }
        "Unknown GPU".to_owned()
    })
    .clone()
}

pub fn probe_system_env(app_elevated: bool) -> SystemEnvSummary {
    SystemEnvSummary {
        windows_build: crate::overlay::windows_build_number(),
        gpu_adapter: probe_gpu_adapter_name(),
        app_elevated,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fso_token_parser_and_stripper_preserve_other_flags_cleanly() {
        assert!(has_disable_fso_token("~ DISABLEDXMAXIMIZEDWINDOWEDMODE"));
        assert!(has_disable_fso_token("~ HIGHDPIAWARE disabledxmaximizedwindowedmode RUNASADMIN"));
        assert!(!has_disable_fso_token("~ HIGHDPIAWARE RUNASADMIN"));
        assert!(!has_disable_fso_token(""));

        assert_eq!(strip_disable_fso_token("~ DISABLEDXMAXIMIZEDWINDOWEDMODE"), None);
        assert_eq!(strip_disable_fso_token("DISABLEDXMAXIMIZEDWINDOWEDMODE"), None);
        assert_eq!(
            strip_disable_fso_token("~ HIGHDPIAWARE DISABLEDXMAXIMIZEDWINDOWEDMODE RUNASADMIN"),
            Some("~ HIGHDPIAWARE RUNASADMIN".to_string())
        );
        assert_eq!(
            strip_disable_fso_token("HIGHDPIAWARE DISABLEDXMAXIMIZEDWINDOWEDMODE"),
            Some("HIGHDPIAWARE".to_string())
        );
    }

    #[test]
    fn global_fso_classification_matches_windows_gameconfigstore_rules() {
        assert!(is_global_fso_disabled(Some(2), None, None, None));
        assert!(is_global_fso_disabled(Some(0), None, Some(1), Some(1)));
        assert!(is_global_fso_disabled(Some(0), Some(2), Some(1), Some(0)));
        assert!(!is_global_fso_disabled(Some(0), Some(2), Some(0), Some(0)));
        assert!(!is_global_fso_disabled(Some(0), Some(0), Some(0), Some(0)));
        assert!(!is_global_fso_disabled(None, None, None, None));

        for op in [
            RegRepairOp::ReadDbdLayers,
            RegRepairOp::OpenDbdLayersWrite,
            RegRepairOp::MissingDbdLayersKey,
            RegRepairOp::WriteDbdLayers,
            RegRepairOp::OpenGlobalFsoWrite,
            RegRepairOp::MissingGlobalFsoKey,
            RegRepairOp::WriteGlobalFso,
        ] {
            let err = RegRepairError { op, win32_code: 5 };
            let ru = err.format(crate::config::UiLang::Ru);
            let en = err.format(crate::config::UiLang::En);
            assert!(!ru.is_empty() && !en.is_empty() && ru != en);
        }
    }

    #[test]
    fn dbd_layer_value_name_matches_paths_and_ignores_other_apps() {
        let steam = r"C:\Program Files (x86)\Steam\steamapps\common\Dead by Daylight\DeadByDaylight\Binaries\Win64\DeadByDaylight-Win64-Shipping.exe";
        let egs = r"D:\Epic\DBD\DeadByDaylight-EGS-Shipping.exe";
        assert!(is_dbd_layer_value_name(steam));
        assert!(is_dbd_layer_value_name(egs));
        assert!(is_dbd_layer_value_name("DeadByDaylight-WinGDK-Shipping.exe"));
        // Launcher exe MUST NOT be targeted for FSO diagnostics or repair!
        assert!(!is_dbd_layer_value_name("DeadByDaylight.exe"));
        assert!(!is_dbd_layer_value_name(r"C:\Games\DBD\DeadByDaylight.exe"));
        assert!(!is_dbd_layer_value_name(r"C:\Games\Valorant\VALORANT-Win64-Shipping.exe"));
        assert!(!is_dbd_layer_value_name(r"C:\Tools\DBDOverlaySuite.exe"));
        assert!(!layer_entry_targets_existing_exe(r"Z:\NonExistentDrive\OldDBD\DeadByDaylight-Win64-Shipping.exe"));
        assert!(layer_entry_targets_existing_exe("DeadByDaylight-Win64-Shipping.exe"));

        // When active Shipping exe is Steam, an EGS flag MUST be ignored; when None, both apply.
        let sample = vec![
            (steam.to_string(), "~ DISABLEDXMAXIMIZEDWINDOWEDMODE".to_string()),
            (egs.to_string(), "~ DISABLEDXMAXIMIZEDWINDOWEDMODE".to_string()),
            (r"C:\Games\DBD\DeadByDaylight.exe".to_string(), "~ DISABLEDXMAXIMIZEDWINDOWEDMODE".to_string()),
        ];
        let scoped_egs = filter_dbd_fso_entries(sample.clone(), Some(egs));
        assert_eq!(scoped_egs.len(), 1);
        assert_eq!(scoped_egs[0].0, egs);
        // Under EAC when only the ToolHelp32 base filename is readable, Steam vs EGS stay isolated!
        let scoped_egs_base = filter_dbd_fso_entries(sample.clone(), Some("DeadByDaylight-EGS-Shipping.exe"));
        assert_eq!(scoped_egs_base.len(), 1);
        assert_eq!(scoped_egs_base[0].0, egs);
        let unscoped = filter_dbd_fso_entries(sample, None);
        assert_eq!(unscoped.len(), 2);
    }

    #[test]
    fn win64_hkey_constants_are_properly_sign_extended() {
        assert_eq!(HKEY_CURRENT_USER as u64, 0xFFFF_FFFF_8000_0001);
        assert_eq!(HKEY_LOCAL_MACHINE as u64, 0xFFFF_FFFF_8000_0002);
        let _ = probe_fso_settings();
        assert!(!probe_gpu_adapter_name().is_empty());
    }
}
