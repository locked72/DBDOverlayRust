mod bloodweb;
mod ds_perks;
mod map;
mod pablo;
mod settings;
mod streak_crosshair;
mod swf;
mod timers;
mod tutorial;
mod updates;

pub(in crate::ui) use bloodweb::catalog_thumbnail;
#[cfg(test)]
pub(in crate::ui) use bloodweb::reorder_priority_item;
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
        egui::Frame::new()
            .fill(Color32::from_rgba_unmultiplied(59, 130, 246, 18))
            .stroke(Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(59, 130, 246, 100)))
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
    let missing_en = !no_packs
        && lang_mode_filter == Some(2)
        && !s.ocr_languages.iter().any(|t| t.to_ascii_lowercase().starts_with("en"));
    let missing_ru = !no_packs
        && lang_mode_filter == Some(3)
        && !s.ocr_languages.iter().any(|t| t.to_ascii_lowercase().starts_with("ru"));
    if !no_packs && !missing_en && !missing_ru {
        return false;
    }

    let dl_err = match &s.ocr_builtin_status {
        BuiltinOcrStatus::Failed(e) => Some(e.as_str()),
        _ => None,
    };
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
            ui.label(text_semibold(title, 12.5, STATUS_WARN));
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
