mod bloodweb;
mod diagnostics;
mod ds_perks;
mod map;
mod overlay_preview;
mod pablo;
mod settings;
mod streak_crosshair;
mod swf;
mod timers;
mod tutorial;
mod updates;

pub(in crate::ui) use bloodweb::catalog_thumbnail;
#[cfg(test)]
pub(in crate::ui) use bloodweb::{draw_bloodweb_elevation_strip, reorder_priority_item};
#[cfg(test)]
pub(in crate::ui) use overlay_preview::{
    build_teammate_perks_preview_pixmap, evaluate_tp_overlay_live_state, TpOverlayLiveState,
    TpOverlayLiveTone,
};
#[cfg(test)]
pub(in crate::ui) use pablo::pablo_controls;
#[cfg(test)]
pub(in crate::ui) use settings::capture_hotkey_input;
#[cfg(test)]
pub(in crate::ui) use swf::swf_network_summary;
#[cfg(test)]
pub(in crate::ui) use tutorial::{TutorialStage, TUTORIAL_STEP_COUNT};
pub(in crate::ui) use tutorial::{TutorialAnchors, TutorialState};
#[cfg(test)]
pub(in crate::ui) use updates::select_update_notes_for_lang;

pub(super) const WIN_OCR_INSTALL_PS: &str =
    "Add-WindowsCapability -Online -Name Language.OCR~~~en-US~0.0.1.0; Add-WindowsCapability -Online -Name Language.OCR~~~ru-RU~0.0.1.0";

pub(super) fn open_windows_language_settings() {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = std::process::Command::new("explorer.exe")
        .arg("ms-settings:regionlanguage")
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

/// Resolves `%LOCALAPPDATA%\DeadByDaylight\Saved\Config\{WindowsClient,EGS,WinGDK,WindowsNoEditor}`
/// preferring the client folder containing the newest `GameUserSettings.ini`.
pub(in crate::ui) fn resolve_dbd_config_folder() -> Option<std::path::PathBuf> {
    crate::config::find_dbd_config_dir()
}

/// Returns `true` when the current overlay process has an elevated (Administrator) Win32 token.
/// Cached once because process elevation never changes after startup.
pub(in crate::ui) fn is_current_process_elevated() -> bool {
    static ELEVATED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ELEVATED.get_or_init(|| {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::Security::{
            GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
                return false;
            }
            let mut elev = TOKEN_ELEVATION::default();
            let mut ret_len = 0u32;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                Some((&mut elev as *mut TOKEN_ELEVATION).cast()),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut ret_len,
            )
            .is_ok();
            let _ = CloseHandle(token);
            ok && elev.TokenIsElevated != 0
        }
    })
}

/// Detects whether an Auto Bloodweb status string indicates a Windows UIPI / missing-admin click failure.
pub(in crate::ui) fn is_bloodweb_elevation_error(status: &str) -> bool {
    let lower = status.to_lowercase();
    lower.contains("sendinput failed")
        || lower.contains("setphysicalcursorpos failed")
        || lower.contains("прав администратора")
        || lower.contains("от имени администратора")
        || lower.contains("run-admin.bat")
        || lower.contains("missing admin rights")
        || lower.contains("input blocked")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::ui) enum RelaunchAdminError {
    Cancelled,
    Failed(String),
}

/// Launches a fresh elevated copy of the current executable via UAC (`ShellExecuteW("runas")`)
/// with `--relaunch-admin` so the new instance waits cleanly for this instance to release its
/// single-instance mutex. Only close the current app when this returns `Ok(())`.
pub(in crate::ui) fn relaunch_as_admin() -> Result<(), RelaunchAdminError> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{GetLastError, ERROR_CANCELLED};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let exe = std::env::current_exe()
        .map_err(|e| RelaunchAdminError::Failed(format!("current_exe: {e}")))?;
    let to_wide = |s: &std::ffi::OsStr| -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        s.encode_wide().chain(std::iter::once(0)).collect()
    };
    let verb: Vec<u16> = "runas\0".encode_utf16().collect();
    let file_w = to_wide(exe.as_os_str());
    let params_w: Vec<u16> = "--relaunch-admin\0".encode_utf16().collect();
    let dir_w = exe.parent().map(|p| to_wide(p.as_os_str()));
    let dir_ptr = dir_w
        .as_ref()
        .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr()));

    let hinst = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(file_w.as_ptr()),
            PCWSTR(params_w.as_ptr()),
            dir_ptr,
            SW_SHOWNORMAL,
        )
    };
    let code = hinst.0 as isize;
    if code > 32 {
        return Ok(());
    }
    let last_err = unsafe { GetLastError() };
    if last_err == ERROR_CANCELLED || code == 5 {
        return Err(RelaunchAdminError::Cancelled);
    }
    Err(RelaunchAdminError::Failed(format!(
        "ShellExecuteW error {code} (Win32 {last_err:?})"
    )))
}

pub(in crate::ui) fn open_folder_in_explorer(dir: &std::path::Path) -> Result<(), String> {
    if !dir.exists() {
        return Err(format!("Папка не найдена: {}", dir.display()));
    }
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("explorer.exe")
        .arg(dir)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Не удалось открыть Проводник: {e}"))
}

pub(in crate::ui) fn open_dbd_config_folder() -> Result<std::path::PathBuf, String> {
    let dir = resolve_dbd_config_folder()
        .ok_or_else(|| "Переменная LOCALAPPDATA не определена".to_string())?;
    open_folder_in_explorer(&dir)?;
    Ok(dir)
}

/// Opens a modern native Windows folder picker (`IFileOpenDialog` with `FOS_PICKFOLDERS`).
pub(in crate::ui) fn browse_local_folder(title: &str) -> Option<std::path::PathBuf> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS,
        SIGDN_FILESYSPATH,
    };
    unsafe {
        let co_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let result = (|| -> Option<std::path::PathBuf> {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let opts = dialog.GetOptions().ok()?;
            dialog
                .SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)
                .ok()?;
            let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
            let _ = dialog.SetTitle(PCWSTR(title_w.as_ptr()));
            dialog.Show(None).ok()?;
            let item = dialog.GetResult().ok()?;
            let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let s = pwstr.to_string().ok();
            CoTaskMemFree(Some(pwstr.0.cast()));
            s.map(std::path::PathBuf::from)
        })();
        if co_hr.is_ok() {
            CoUninitialize();
        }
        result
    }
}

/// Renders a live progress or actionable fallback banner whenever OCR is downloading,
/// missing both Windows OCR and cached built-in models, or missing the selected RU/EN language.
/// Returns `true` when the user clicked the 1-click button to download/retry built-in offline OCR.
pub(super) fn draw_ocr_missing_banner(
    ui: &mut crate::ui::egui::Ui,
    s: &mut crate::ui::SharedRuntime,
    lang: crate::config::UiLang,
    lang_mode_filter: Option<i32>,
) -> bool {
    use crate::ui::*;
    use crate::vision::BuiltinOcrStatus;
    if !s.ocr_initialized {
        return false;
    }
    let palette = ui_palette(ui);

    // 1. Live non-blocking download progress for automatic Built-in Offline OCR (no UAC needed!).
    if let BuiltinOcrStatus::Downloading { done_bytes, total_bytes } = &s.ocr_builtin_status {
        let total = (*total_bytes).max(1);
        let frac = (*done_bytes as f32 / total as f32).clamp(0.0, 1.0);
        let done_mb = *done_bytes as f64 / (1024.0 * 1024.0);
        let total_mb = total as f64 / (1024.0 * 1024.0);
        ui.add_space(8.0);
        let (dl_fill, dl_stroke) = if palette.quiet {
            (palette.card, palette.strong_border)
        } else {
            (
                Color32::from_rgba_unmultiplied(59, 130, 246, 18),
                Color32::from_rgba_unmultiplied(59, 130, 246, 100),
            )
        };
        egui::Frame::new()
            .fill(dl_fill)
            .stroke(Stroke::new(1.0_f32, dl_stroke))
            .corner_radius(CornerRadius::same(R_CONTROL))
            .inner_margin(egui::Margin::symmetric(12, 9))
            .show(ui, |ui| {
                ui.label(text_semibold(
                    lang.t(
                        "Загрузка встроенного офлайн OCR (RU + EN)…",
                        "Downloading built-in offline OCR (RU + EN)…",
                    ),
                    12.5,
                    palette.accent,
                ));
                ui.add_space(3.0);
                ui.label(
                    RichText::new(format!(
                        "{:.1} / {:.1} {} — {}",
                        done_mb,
                        total_mb,
                        lang.t("МБ", "MB"),
                        lang.t(
                            "включится автоматически, без прав администратора и перезапуска",
                            "activates automatically, no admin rights or restart needed",
                        )
                    ))
                    .size(11.5)
                    .color(palette.secondary),
                );
                ui.add_space(5.0);
                ui.add(egui::ProgressBar::new(frac).desired_height(6.0));
            });
        return false;
    }

    let no_packs = s.ocr_languages.is_empty();
    let has_en = s
        .ocr_languages
        .iter()
        .any(|t| t.to_ascii_lowercase().starts_with("en"));
    let has_ru = s
        .ocr_languages
        .iter()
        .any(|t| t.to_ascii_lowercase().starts_with("ru"));
    let missing_en = !no_packs && lang_mode_filter == Some(2) && !has_en;
    let missing_ru = !no_packs && lang_mode_filter == Some(3) && !has_ru;
    let missing_supplement = !no_packs
        && !missing_en
        && !missing_ru
        && (!has_en || !has_ru)
        && !matches!(s.ocr_builtin_status, BuiltinOcrStatus::Ready);
    if !no_packs && !missing_en && !missing_ru && !missing_supplement {
        return false;
    }

    let dl_err = match &s.ocr_builtin_status {
        BuiltinOcrStatus::Failed(e) => Some(e.as_str()),
        _ => None,
    };

    // Compact non-alarming supplemental banner when native Windows OCR is installed for one
    // language (e.g. Russian-only Windows) and the offline RU+EN supplement is not loaded yet
    // (e.g. offline first launch failed) — hidden completely once both RU and EN are available!
    if missing_supplement {
        let mut trigger_builtin_dl = false;
        let title = if !has_en && !has_ru {
            lang.t(
                "Нет RU + EN пакетов OCR — можно добавить встроенный OCR",
                "RU + EN OCR packs missing — built-in offline supplement available",
            )
        } else if !has_en {
            lang.t(
                "Нет English OCR (en-US) — для английских уведомлений и карт",
                "English OCR pack missing — needed for English toasts & maps",
            )
        } else {
            lang.t(
                "Нет русского OCR (ru-RU) — для русских уведомлений и карт",
                "Russian OCR pack missing — needed for Russian toasts & maps",
            )
        };
        let desc = if let Some(err) = dl_err {
            format!(
                "{} ({err})",
                lang.t(
                    "Фоновая загрузка дополнения OCR (RU + EN, 9.8 МБ) не удалась. Когда появится интернет, нажмите кнопку ниже.",
                    "Background OCR supplement download (RU + EN, 9.8 MB) failed. Click below to retry once online.",
                )
            )
        } else {
            lang.t(
                "Установите встроенное офлайн-дополнение OCR (RU + EN, 9.8 МБ, без прав администратора), чтобы распознавать уведомления на обоих языках.",
                "Download the built-in offline OCR supplement (RU + EN, 9.8 MB, no admin rights) to read notifications in both languages.",
            )
            .to_string()
        };
        let dl_failed = dl_err.is_some();
        let (fill, stroke) = if palette.quiet {
            (palette.card, palette.strong_border)
        } else {
            (
                Color32::from_rgba_unmultiplied(59, 130, 246, 14),
                Color32::from_rgba_unmultiplied(59, 130, 246, 78),
            )
        };
        ui.add_space(6.0);
        egui::Frame::new()
            .fill(fill)
            .stroke(Stroke::new(1.0_f32, stroke))
            .corner_radius(CornerRadius::same(R_CONTROL))
            .inner_margin(egui::Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.label(text_semibold(title, 12.0, palette.text));
                ui.add_space(2.0);
                ui.label(RichText::new(desc).size(11.2).color(palette.secondary));
                ui.add_space(5.0);
                ui.horizontal_wrapped(|ui| {
                    let dl_lbl = if dl_failed {
                        lang.t("Повторить загрузку OCR (9.8 МБ)", "Retry OCR Download (9.8 MB)")
                    } else {
                        lang.t("Скачать RU+EN OCR (9.8 МБ)", "Download RU+EN OCR (9.8 MB)")
                    };
                    if primary_button(ui, dl_lbl, Vec2::new(0.0, 24.0)).clicked() {
                        trigger_builtin_dl = true;
                    }
                    if secondary_button(
                        ui,
                        lang.t("Перепроверить OCR", "Re-check OCR"),
                        Vec2::new(0.0, 24.0),
                    )
                    .clicked()
                    {
                        s.request_ocr_reload();
                    }
                });
            });
        return trigger_builtin_dl;
    }
    let title = if no_packs {
        lang.t(
            "OCR ещё не готов (нет пакетов Windows OCR)",
            "OCR not ready yet (no Windows OCR packs installed)",
        )
    } else if missing_en {
        lang.t(
            "Выбран режим EN, но в Windows нет OCR-пакета English (en-US)",
            "EN OCR mode selected, but Windows English (en-US) OCR pack is missing",
        )
    } else {
        lang.t(
            "Выбран режим RU, но в Windows нет OCR-пакета Русский (ru-RU)",
            "RU OCR mode selected, but Windows Russian (ru-RU) OCR pack is missing",
        )
    };
    let desc = if no_packs {
        if let Some(err) = dl_err {
            format!(
                "{} ({err})",
                lang.t(
                    "Не удалось автоматически скачать встроенный офлайн OCR (9.8 МБ). Проверьте интернет и нажмите «Повторить загрузку», либо установите пакеты Windows OCR.",
                    "Could not auto-download built-in offline OCR (9.8 MB). Check your internet and click 'Retry Download', or install Windows OCR packs.",
                )
            )
        } else {
            lang.t(
                "Можно в 1 клик скачать встроенный офлайн OCR (RU + EN, 9.8 МБ, без прав администратора) или установить языковые пакеты Windows OCR.",
                "Download built-in offline OCR in 1 click (RU + EN, 9.8 MB, no admin rights) or install Windows OCR language packs.",
            )
            .to_string()
        }
    } else if let Some(err) = dl_err {
        format!(
            "{} ({err})",
            lang.t(
                "Не удалось скачать встроенный офлайн OCR (RU + EN, 9.8 МБ). Проверьте интернет и нажмите «Повторить загрузку», либо переключите «Языки OCR» на «Все».",
                "Could not download built-in offline OCR (RU + EN, 9.8 MB). Check your internet and click 'Retry Download', or switch 'OCR Languages' to 'All'.",
            )
        )
    } else {
        lang.t(
            "Скачайте встроенный офлайн OCR (RU + EN, 9.8 МБ, без прав админа) или переключите «Языки OCR» на «Все».",
            "Download built-in offline OCR (RU + EN, 9.8 MB, no admin rights) or switch 'OCR Languages' to 'All'.",
        )
        .to_string()
    };

    let dl_failed = dl_err.is_some();
    let mut trigger_builtin_dl = false;
    ui.add_space(8.0);
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(245, 158, 11, 20))
        .stroke(Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(245, 158, 11, 110)))
        .corner_radius(CornerRadius::same(R_CONTROL))
        .inner_margin(egui::Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.label(text_semibold(title, 12.5, palette.status_warn));
            ui.add_space(3.0);
            ui.label(RichText::new(desc).size(11.5).color(palette.secondary));
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                let dl_lbl = if dl_failed {
                    lang.t("Повторить загрузку (9.8 МБ)", "Retry Download (9.8 MB)")
                } else {
                    lang.t("Скачать встроенный OCR (9.8 МБ)", "Download Built-in OCR (9.8 MB)")
                };
                if primary_button(ui, dl_lbl, Vec2::new(0.0, 26.0)).clicked() {
                    trigger_builtin_dl = true;
                }
                if secondary_button(
                    ui,
                    lang.t("Языки Windows", "Windows Language Settings"),
                    Vec2::new(0.0, 26.0),
                )
                .clicked()
                {
                    open_windows_language_settings();
                }
                if secondary_button(
                    ui,
                    lang.t("Копировать команду PowerShell", "Copy PowerShell Command"),
                    Vec2::new(0.0, 26.0),
                )
                .clicked()
                {
                    ui.ctx().copy_text(WIN_OCR_INSTALL_PS.to_string());
                    s.ocr_status = lang
                        .t(
                            "Команда PowerShell скопирована — выполните от администратора",
                            "PowerShell command copied — run as Administrator",
                        )
                        .into();
                }
                if secondary_button(
                    ui,
                    lang.t("Перепроверить OCR", "Re-check OCR"),
                    Vec2::new(0.0, 26.0),
                )
                .clicked()
                {
                    s.request_ocr_reload();
                }
            });
        });
    trigger_builtin_dl
}
