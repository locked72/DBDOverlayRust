mod bloodweb;
mod ds_perks;
mod map;
mod pablo;
mod settings;
mod streak_crosshair;
mod timers;
mod updates;

pub(in crate::ui) use bloodweb::catalog_thumbnail;
#[cfg(test)]
pub(in crate::ui) use bloodweb::reorder_priority_item;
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

/// Renders a crisp amber warning box whenever Windows OCR packs are missing (or the chosen
/// `lang_mode_filter` language is absent), with 1-click Language Settings, PowerShell copy,
/// and live OCR reload so users never wonder why Map or Hex auto-detection isn't firing.
pub(super) fn draw_ocr_missing_banner(
    ui: &mut crate::ui::egui::Ui,
    s: &mut crate::ui::SharedRuntime,
    lang: crate::config::UiLang,
    lang_mode_filter: Option<i32>,
) {
    use crate::ui::*;
    if !s.ocr_initialized {
        return;
    }
    let no_packs = s.ocr_languages.is_empty();
    let missing_en = !no_packs
        && lang_mode_filter == Some(2)
        && !s.ocr_languages.iter().any(|t| t.to_ascii_lowercase().starts_with("en"));
    let missing_ru = !no_packs
        && lang_mode_filter == Some(3)
        && !s.ocr_languages.iter().any(|t| t.to_ascii_lowercase().starts_with("ru"));
    if !no_packs && !missing_en && !missing_ru {
        return;
    }

    let palette = ui_palette(ui);
    let title = if no_packs {
        lang.t(
            "В Windows не установлены языковые пакеты OCR",
            "No Windows OCR language packs installed",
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
        lang.t(
            "Из-за этого автодетект карт и названий порч не может читать текст с экрана. Установите OCR-пакеты (en-US / ru-RU) в Параметрах Windows или через PowerShell от имени администратора, затем нажмите «Перепроверить OCR».",
            "Without Windows OCR packs, automatic Map and Hex name recognition cannot read screen text. Install en-US / ru-RU OCR packs in Windows Settings or via Admin PowerShell, then click 'Re-check OCR'.",
        )
    } else {
        lang.t(
            "Переключите «Языки OCR» на «Все» или установите нужный языковой пакет Windows OCR.",
            "Switch 'OCR Languages' to 'All' or install the matching Windows OCR language pack.",
        )
    };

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
}
