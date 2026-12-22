use super::super::*;
use crate::swf::{
    detect_local_ips, sanitize_nick, LocalIpCandidate, SwfConnState, SwfMode, SWF_DEFAULT_PORT,
};

fn format_chase_mm_ss(sec: f64) -> String {
    let total = sec.max(0.0).floor() as u64;
    format!("{}:{:02}", total / 60, total % 60)
}

impl DbdSuiteApp {
    pub(in crate::ui) fn ui_swf(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let lang = current_lang(ctx);
        let palette = ui_palette(ui);

        let ips_id = egui::Id::new("swf_detected_local_ips");
        let ip_idx_id = egui::Id::new("swf_selected_ip_idx");
        let copied_id = egui::Id::new("swf_copied_at");
        let last_copied_code_id = egui::Id::new("swf_last_copied_code");
        let err_id = egui::Id::new("swf_action_err");
        let adv_id = egui::Id::new("swf_show_advanced");

        let copied_recently = ctx
            .data(|d| d.get_temp::<Instant>(copied_id))
            .is_some_and(|at| at.elapsed() < Duration::from_secs(2));
        let mut action_err: Option<String> = ctx
            .data(|d| d.get_temp::<Option<String>>(err_id))
            .flatten();
        let mut show_advanced: bool = ctx.data(|d| d.get_temp::<bool>(adv_id)).unwrap_or(false);

        page_header(
            ui,
            lang.t("SWF Пати", "SWF Party"),
            lang.t(
                "Нажмите «Создать комнату» и отправьте короткий код друзьям — карта, порчи, перки и погони синхронизируются автоматически",
                "Click 'Create Room' and share the short code with friends — Map, Hexes, Perks, and Chases sync automatically",
            ),
        );

        // Snapshot everything needed under a brief read lock so UI rendering, `detect_local_ips()`,
        // and clipboard operations NEVER hold `self.shared` write lock against the 60 Hz engine!
        let (
            snap,
            last_event_note,
            has_map_peer,
            has_hex_peer,
            mut swf_nick,
            mut swf_last_invite,
            mut swf_relay_url,
            mut swf_direct_port,
            mut swf_sync_map,
            mut swf_sync_hex,
            mut swf_sync_perks,
            mut swf_sync_chase,
            mut swf_economy_mode,
            mut swf_party_enabled,
            mut swf_party_only_in_chase,
            mut swf_party_scale,
            mut swf_party_opacity,
        ) = {
            let s = self.shared.read_or_recover();
            (
                s.swf.snapshot(),
                s.swf.last_event_note.clone(),
                s.swf.has_remote_map_scanner(),
                s.swf.has_remote_hex_scanner(),
                s.cfg.swf_nick.clone(),
                s.cfg.swf_last_invite.clone(),
                s.cfg.swf_relay_url.clone(),
                s.cfg.swf_direct_port,
                s.cfg.swf_sync_map,
                s.cfg.swf_sync_hex,
                s.cfg.swf_sync_perks,
                s.cfg.swf_sync_chase,
                s.cfg.swf_economy_mode,
                s.cfg.swf_party.enabled,
                s.cfg.swf_party_only_in_chase,
                s.cfg.swf_party.scale,
                s.cfg.swf_party.opacity,
            )
        };

        enum SwfUiAction {
            Leave,
            CreateRoom,
            JoinAuto,
            StartDirectHost { adv_ip: String },
            SetAdvertisedIp(String),
        }

        let mut changed_cfg = false;
        let mut overlays_dirty = false;
        let mut reset_pos = false;
        let mut pending_action: Option<SwfUiAction> = None;
        // On fatal room errors (`room_full` / `wrong_code` / `version_mismatch`), return to the
        // join/create form immediately alongside the error banner instead of trapping the user!
        let active = snap.mode != SwfMode::Disconnected && snap.state != SwfConnState::Error;

        // ── Card 1: 1-Click Room Code (dbd-map-overlay style!) ──
        surface_card(ui, |ui| {
            ui.horizontal(|ui| {
                let (dot_col, badge_text) = match snap.state {
                    SwfConnState::Connected => {
                        let lbl = match snap.mode {
                            SwfMode::Cloud => lang.t("Комната активна", "Room Active"),
                            SwfMode::Relay => lang.t("Комната активна (Свой Relay)", "Room Active (Custom Relay)"),
                            SwfMode::DirectHost => lang.t("Локальный хост (LAN / VPN)", "Direct Host (LAN / VPN)"),
                            SwfMode::DirectClient => lang.t("Подключено (LAN / VPN)", "Connected (LAN / VPN)"),
                            SwfMode::Disconnected => lang.t("Не в комнате", "Not in a room"),
                        };
                        (STATUS_OK, lbl)
                    }
                    SwfConnState::Connecting => (STATUS_WARN, lang.t("Подключение к комнате…", "Connecting to room…")),
                    SwfConnState::Reconnecting => (STATUS_WARN, lang.t("Переподключение…", "Reconnecting…")),
                    SwfConnState::Error => (DANGER_TEXT, lang.t("Ошибка подключения", "Connection Error")),
                    SwfConnState::Disconnected => (STATUS_IDLE, lang.t("Не в комнате", "Not in a room")),
                };
                status_dot(ui, dot_col);
                ui.label(text_semibold(badge_text, 13.5, palette.text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if snap.state == SwfConnState::Connected {
                        let is_local_host = snap.mode == SwfMode::DirectHost
                            || snap.members.iter().any(|m| m.is_local && m.is_host);
                        let rtt_txt = match snap.rtt_ms {
                            Some(0) if is_local_host => "HOST".to_string(),
                            Some(0) => "<1 ms".to_string(),
                            Some(ms) => format!("{ms} ms"),
                            None => "…".to_string(),
                        };
                        egui::Frame::new()
                            .fill(palette.track)
                            .stroke(Stroke::new(1.0_f32, palette.border))
                            .corner_radius(CornerRadius::same(R_MICRO))
                            .inner_margin(egui::Margin::symmetric(7, 2))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!("{}/4 · {}", snap.members.len(), rtt_txt))
                                        .monospace()
                                        .size(11.0)
                                        .color(STATUS_OK),
                                );
                            });
                    }
                });
            });

            if let Some(err) = action_err.as_deref().or(snap.error.as_deref()) {
                ui.add_space(6.0);
                egui::Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(239, 68, 68, 18))
                    .stroke(Stroke::new(
                        1.0_f32,
                        Color32::from_rgba_unmultiplied(239, 68, 68, 96),
                    ))
                    .corner_radius(CornerRadius::same(R_CONTROL))
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.label(RichText::new(err).size(11.5).color(DANGER_TEXT));
                    });
            }

            ui.add_space(10.0);

            if active {
                // If primary broker failed over to backup (`H-...`), auto-update clipboard so user
                // never pastes the stale pre-failover code into Discord!
                if snap.failover_used && !snap.invite_text.is_empty() {
                    let prev_copied: String = ctx
                        .data(|d| d.get_temp::<String>(last_copied_code_id))
                        .unwrap_or_default();
                    if prev_copied != snap.invite_text {
                        ctx.copy_text(snap.invite_text.clone());
                        ctx.data_mut(|d| {
                            d.insert_temp(last_copied_code_id, snap.invite_text.clone());
                            d.insert_temp(copied_id, Instant::now());
                        });
                    }
                    egui::Frame::new()
                        .fill(Color32::from_rgba_unmultiplied(245, 158, 11, 18))
                        .stroke(Stroke::new(
                            1.0_f32,
                            Color32::from_rgba_unmultiplied(245, 158, 11, 96),
                        ))
                        .corner_radius(CornerRadius::same(R_CONTROL))
                        .inner_margin(egui::Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(lang.t(
                                    "Основной сервер недоступен — комната открыта на резервном сервере (обновлённый код скопирован в буфер).",
                                    "Primary server unavailable — room opened on backup server (updated code copied to clipboard).",
                                ))
                                .size(11.0)
                                .color(STATUS_WARN),
                            );
                        });
                    ui.add_space(6.0);
                }

                let is_direct = matches!(snap.mode, SwfMode::DirectHost | SwfMode::DirectClient);
                ui.label(
                    RichText::new(if is_direct {
                        lang.t("Приглашение для прямого подключения (VPN / LAN):", "Direct VPN / LAN invite:")
                    } else {
                        lang.t(
                            "Код комнаты — отправьте этот код друзьям (например, в Discord):",
                            "Room Code — send this short code to your friends:",
                        )
                    })
                    .size(11.5)
                    .color(palette.secondary),
                );
                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    // Clean prominent code pill (no links!)
                    egui::Frame::new()
                        .fill(palette.track)
                        .stroke(Stroke::new(1.0_f32, palette.accent))
                        .corner_radius(CornerRadius::same(R_CONTROL))
                        .inner_margin(egui::Margin::symmetric(14, 5))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(&snap.invite_text)
                                    .monospace()
                                    .strong()
                                    .size(if is_direct { 13.5 } else { 18.0 })
                                    .color(palette.text),
                            );
                        });
                    ui.add_space(6.0);
                    let copy_lbl = if copied_recently {
                        lang.t("Скопировано!", "Copied!")
                    } else if is_direct {
                        lang.t("Копировать", "Copy")
                    } else {
                        lang.t("Копировать код", "Copy Code")
                    };
                    if primary_button(ui, copy_lbl, Vec2::new(128.0, 32.0)).clicked() {
                        ctx.copy_text(snap.invite_text.clone());
                        ctx.data_mut(|d| {
                            d.insert_temp(last_copied_code_id, snap.invite_text.clone());
                            d.insert_temp(copied_id, Instant::now());
                        });
                    }
                    if danger_button(ui, lang.t("Выйти", "Leave"), Vec2::new(92.0, 32.0)).clicked() {
                        pending_action = Some(SwfUiAction::Leave);
                    }
                });

                if !last_event_note.is_empty() || snap.tx_count > 0 || snap.rx_count > 0 {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if !last_event_note.is_empty() {
                            ui.label(
                                RichText::new(format!(
                                    "{}: {}",
                                    lang.t("Последнее событие", "Last sync"),
                                    last_event_note
                                ))
                                .size(11.0)
                                .color(palette.secondary),
                            );
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("TX {} · RX {}", snap.tx_count, snap.rx_count))
                                    .monospace()
                                    .size(10.5)
                                    .color(palette.muted),
                            );
                        });
                    });
                }
            } else {
                // Disconnected state: super clean 1-click Create Room + Join by Code!
                ui.horizontal(|ui| {
                    ui.label(text_medium(lang.t("Ваш ник:", "Your nickname:"), 12.5, palette.text));
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut swf_nick)
                                .desired_width(210.0)
                                .char_limit(24)
                                .hint_text("Survivor"),
                        )
                        .changed()
                    {
                        changed_cfg = true;
                    }
                    ui.add_space(8.0);
                    if primary_button(
                        ui,
                        lang.t("Создать комнату", "Create Room"),
                        Vec2::new(165.0, 30.0),
                    )
                    .clicked()
                    {
                        pending_action = Some(SwfUiAction::CreateRoom);
                    }
                });

                ui.add_space(10.0);
                row_divider(ui);
                ui.add_space(10.0);

                ui.label(text_medium(
                    lang.t("Подключиться к другу по коду комнаты", "Join a Friend by Room Code"),
                    12.5,
                    palette.text,
                ));
                ui.add_space(5.0);
                ui.horizontal(|ui| {
                    let field_w = (ui.available_width() - 135.0).max(180.0);
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut swf_last_invite)
                            .desired_width(field_w)
                            .font(egui::FontId::monospace(14.0))
                            .hint_text(lang.t(
                                "Введите 6-значный код (например, K7M9P2)",
                                "Enter 6-char room code (e.g. K7M9P2)",
                            )),
                    );
                    if resp.changed() {
                        changed_cfg = true;
                    }
                    let enter_pressed =
                        resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if primary_button(ui, lang.t("Подключиться", "Join"), Vec2::new(122.0, 28.0))
                        .clicked()
                        || enter_pressed
                    {
                        pending_action = Some(SwfUiAction::JoinAuto);
                    }
                });
            }
        });

        // ── Card 2: Live Party Roster (when connected) ──
        if snap.state == SwfConnState::Connected {
            ui.add_space(12.0);
            surface_card(ui, |ui| {
                section_label(ui, lang.t("УЧАСТНИКИ ПАТИ", "PARTY MEMBERS"));
                ui.add_space(6.0);
                let now = Instant::now();
                for (i, m) in snap.members.iter().enumerate() {
                    if i > 0 {
                        row_divider(ui);
                    }
                    ui.horizontal(|ui| {
                        let dot_col = if m.in_chase {
                            Color32::from_rgb(255, 118, 86)
                        } else {
                            STATUS_OK
                        };
                        status_dot(ui, dot_col);
                        let mut title = m.nick.clone();
                        if m.is_local {
                            title.push_str(lang.t(" (вы)", " (you)"));
                        }
                        if m.is_host {
                            title.push_str(lang.t(" · хост", " · host"));
                        }
                        ui.label(text_medium(&title, 12.8, palette.text));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if m.in_chase {
                                let txt = format!(
                                    "{} {}",
                                    lang.t("В ПОГОНЕ", "IN CHASE"),
                                    format_chase_mm_ss(m.live_chase_sec(now))
                                );
                                ui.label(
                                    RichText::new(txt)
                                        .monospace()
                                        .strong()
                                        .size(12.0)
                                        .color(Color32::from_rgb(255, 148, 112)),
                                );
                            } else if let Some(last) = m.last_chase_sec {
                                ui.label(
                                    RichText::new(format!(
                                        "{} {}",
                                        lang.t("Посл. погоня", "Last chase"),
                                        format_chase_mm_ss(last)
                                    ))
                                    .monospace()
                                    .size(11.5)
                                    .color(palette.muted),
                                );
                            } else {
                                ui.label(
                                    RichText::new(lang.t("Готов", "Ready"))
                                        .size(11.5)
                                        .color(palette.muted),
                                );
                            }
                        });
                    });
                }
            });
        }

        // ── Card 3: Sync Subsystems & Performance (Economy Mode) ──
        ui.add_space(12.0);
        surface_card(ui, |ui| {
            section_label(
                ui,
                lang.t("СИНХРОНИЗАЦИЯ И ПРОИЗВОДИТЕЛЬНОСТЬ", "SYNC & PERFORMANCE"),
            );
            ui.add_space(6.0);

            if setting_toggle_row(
                ui,
                lang.t("Карта и коллауты", "Map & Callouts"),
                Some(lang.t(
                    "Кто первым задетектил карту — открывает её всем (у каждого схема его автора)",
                    "First teammate to detect the map shares it with everyone (using each player's own creator)",
                )),
                None,
                &mut swf_sync_map,
            ) {
                changed_cfg = true;
            }
            row_divider(ui);
            if setting_toggle_row(
                ui,
                lang.t("Раскрытые порчи (Hex)", "Revealed Hexes"),
                Some(lang.t(
                    "Порча, замеченная одним игроком, мгновенно отображается у всей пати",
                    "Any Hex detected by one teammate appears immediately for the whole party",
                )),
                None,
                &mut swf_sync_hex,
            ) {
                changed_cfg = true;
            }
            row_divider(ui);
            if setting_toggle_row(
                ui,
                lang.t("Перки тиммейтов (Tab)", "Teammate Perks (Tab)"),
                Some(lang.t(
                    "Достаточно одному игроку нажать Tab — слоты автоматически разложатся у всех",
                    "Only one teammate needs to press Tab — perks remap onto everyone's HUD slots",
                )),
                None,
                &mut swf_sync_perks,
            ) {
                changed_cfg = true;
            }
            row_divider(ui);
            if setting_toggle_row(
                ui,
                lang.t("Статус погони пати (Pablo)", "Party Chase Status (Pablo)"),
                Some(lang.t(
                    "Отправляет начало/конец вашей погони и показывает, кто сейчас в погоне",
                    "Shares when your chase starts/ends and displays who is currently being chased",
                )),
                None,
                &mut swf_sync_chase,
            ) {
                changed_cfg = true;
            }
            row_divider(ui);
            if setting_toggle_row(
                ui,
                lang.t(
                    "Эконом-режим гостя (0% OCR Карты и Порч)",
                    "Guest Economy Mode (0% Map & Hex OCR)",
                ),
                Some(lang.t(
                    "Пока в пати есть другой игрок со сканером, ваш ПК отключает локальный OCR интро карты и полосы порч — экономит CPU/GPU",
                    "While another party member has scanning enabled, skips local Map Intro OCR & Hex strip capture — saves CPU/GPU",
                )),
                None,
                &mut swf_economy_mode,
            ) {
                changed_cfg = true;
            }
            if swf_economy_mode && snap.state == SwfConnState::Connected {
                let active_econ = (swf_sync_map && has_map_peer)
                    || (swf_sync_hex && has_hex_peer);
                ui.add_space(4.0);
                if active_econ {
                    ui.label(
                        RichText::new(lang.t(
                            "✓ Эконом-режим активен: локальный OCR пропускается (сканирует тиммейт).",
                            "✓ Economy Mode active: local OCR skipped (covered by teammate).",
                        ))
                        .size(11.0)
                        .color(STATUS_OK),
                    );
                } else if snap.members.len() > 1 {
                    ui.label(
                        RichText::new(lang.t(
                            "⚠ У остальных в пати тоже включён эконом-режим (или выключен детектор) — локальный OCR остаётся активен автоматически.",
                            "⚠ All peers also have Economy Mode on (or detectors off) — local OCR stays active automatically.",
                        ))
                        .size(11.0)
                        .color(STATUS_WARN),
                    );
                }
            }
        });

        // ── Card 4: Party Mini-Overlay Settings ──
        ui.add_space(12.0);
        surface_card(ui, |ui| {
            section_label(ui, lang.t("МИНИ-ОВЕРЛЕЙ ПАТИ", "PARTY MINI-OVERLAY"));
            ui.add_space(6.0);
            if setting_toggle_row(
                ui,
                lang.t(
                    "Показывать мини-оверлей пати поверх игры",
                    "Show Party mini-overlay over game",
                ),
                Some(lang.t(
                    "Компактная плашка с активными погонями тиммейтов (перетаскивается в режиме «Перемещение»)",
                    "Compact live teammate chase pill (draggable in Move Mode / HUD Layout)",
                )),
                None,
                &mut swf_party_enabled,
            ) {
                overlays_dirty = true;
                changed_cfg = true;
            }
            row_divider(ui);
            if setting_toggle_row(
                ui,
                lang.t("Показывать только во время погони", "Show only during active chase"),
                Some(lang.t(
                    "Скрывает плашку, когда никто из пати не в погоне — ноль лишнего на экране",
                    "Hides the pill when nobody is in chase — zero screen clutter",
                )),
                None,
                &mut swf_party_only_in_chase,
            ) {
                overlays_dirty = true;
                changed_cfg = true;
            }
            row_divider(ui);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(text_medium(lang.t("Масштаб:", "Scale:"), 12.0, palette.secondary));
                if clean_slider(ui, &mut swf_party_scale, 70..=160, "%", 130.0) {
                    overlays_dirty = true;
                    changed_cfg = true;
                }
                ui.add_space(14.0);
                ui.label(text_medium(
                    lang.t("Прозрачность:", "Opacity:"),
                    12.0,
                    palette.secondary,
                ));
                if clean_slider(ui, &mut swf_party_opacity, 35..=100, "%", 130.0) {
                    overlays_dirty = true;
                    changed_cfg = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if secondary_button(
                        ui,
                        lang.t("Сбросить позицию", "Reset Pos"),
                        Vec2::new(0.0, 26.0),
                    )
                    .clicked()
                    {
                        reset_pos = true;
                        overlays_dirty = true;
                        changed_cfg = true;
                    }
                });
            });
        });

        // ── Card 5: Optional Advanced Settings (Custom Relay / Direct LAN Host) ──
        ui.add_space(12.0);
        surface_card(ui, |ui| {
            ui.horizontal(|ui| {
                section_label(
                    ui,
                    lang.t(
                        "ДОПОЛНИТЕЛЬНО (СВОЙ RELAY ИЛИ ПРЯМОЙ ХОСТ)",
                        "ADVANCED (CUSTOM RELAY OR DIRECT HOST)",
                    ),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let toggle_lbl = if show_advanced {
                        lang.t("Свернуть", "Hide")
                    } else {
                        lang.t("Развернуть", "Expand")
                    };
                    if secondary_button(ui, toggle_lbl, Vec2::new(0.0, 24.0)).clicked() {
                        show_advanced = !show_advanced;
                    }
                });
            });
            if show_advanced {
                ui.add_space(8.0);
                ui.label(
                    RichText::new(lang.t(
                        "По умолчанию комнаты работают автоматически через встроенный зашифрованный облачный канал (E2EE) по 6-значному коду — ничего настраивать не нужно.",
                        "By default rooms work automatically via built-in E2EE cloud sync using a 6-char code — zero setup required.",
                    ))
                    .size(11.0)
                    .color(palette.muted),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(text_medium(
                        lang.t("Свой Relay URL (опционально):", "Custom Relay URL (optional):"),
                        12.0,
                        palette.secondary,
                    ));
                    let field_w = (ui.available_width() - 20.0).max(160.0);
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut swf_relay_url)
                                .desired_width(field_w)
                                .font(egui::FontId::monospace(12.0))
                                .hint_text("wss://dbd-swf-relay.your-name.workers.dev"),
                        )
                        .changed()
                    {
                        changed_cfg = true;
                    }
                });
                ui.add_space(8.0);
                let mut local_ips: Vec<LocalIpCandidate> = ctx
                    .data(|d| d.get_temp::<Vec<LocalIpCandidate>>(ips_id))
                    .unwrap_or_else(|| {
                        let detected = detect_local_ips();
                        ctx.data_mut(|d| d.insert_temp(ips_id, detected.clone()));
                        detected
                    });
                let mut selected_ip_idx: usize = ctx
                    .data(|d| d.get_temp::<usize>(ip_idx_id))
                    .unwrap_or(0)
                    .min(local_ips.len().saturating_sub(1));

                ui.horizontal_wrapped(|ui| {
                    ui.label(text_medium(
                        lang.t("Локальный TCP порт:", "Direct TCP Port:"),
                        12.0,
                        palette.secondary,
                    ));
                    let mut port_val = swf_direct_port as i32;
                    if ui
                        .add(egui::DragValue::new(&mut port_val).range(1024..=65535))
                        .changed()
                    {
                        swf_direct_port = port_val.clamp(1024, 65535) as u16;
                        changed_cfg = true;
                    }
                    if secondary_button(ui, lang.t("По умолчанию", "Default"), Vec2::new(0.0, 24.0))
                        .clicked()
                    {
                        swf_direct_port = SWF_DEFAULT_PORT;
                        changed_cfg = true;
                    }
                    if secondary_button(
                        ui,
                        lang.t("Прямой хост (Radmin / LAN)", "Start Direct Host (VPN / LAN)"),
                        Vec2::new(0.0, 24.0),
                    )
                    .clicked()
                    {
                        let adv_ip = local_ips
                            .get(selected_ip_idx)
                            .map(|c| c.ip.clone())
                            .unwrap_or_else(|| "127.0.0.1".to_string());
                        pending_action = Some(SwfUiAction::StartDirectHost { adv_ip });
                    }
                    if secondary_button(ui, lang.t("Обновить IP", "Refresh IPs"), Vec2::new(0.0, 24.0))
                        .clicked()
                    {
                        local_ips = detect_local_ips();
                        selected_ip_idx = selected_ip_idx.min(local_ips.len().saturating_sub(1));
                        ctx.data_mut(|d| d.insert_temp(ips_id, local_ips.clone()));
                    }
                });
                if snap.mode == SwfMode::DirectHost && !local_ips.is_empty() {
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        for (idx, cand) in local_ips.iter().enumerate() {
                            let lbl = format!("{} ({})", lang.t(cand.label_ru, cand.label_en), cand.ip);
                            if filter_chip(ui, idx == selected_ip_idx, &lbl).clicked() {
                                selected_ip_idx = idx;
                                pending_action = Some(SwfUiAction::SetAdvertisedIp(cand.ip.clone()));
                                ctx.data_mut(|d| d.insert_temp(ip_idx_id, idx));
                            }
                        }
                    });
                }
                ctx.data_mut(|d| d.insert_temp(ip_idx_id, selected_ip_idx));
            }
        });

        let mut clipboard_copy: Option<(String, bool)> = None;
        if changed_cfg || overlays_dirty || pending_action.is_some() {
            let mut s = self.shared.write_or_recover();
            if changed_cfg {
                s.cfg.swf_nick = swf_nick;
                s.cfg.swf_last_invite = swf_last_invite;
                s.cfg.swf_relay_url = swf_relay_url;
                s.cfg.swf_direct_port = swf_direct_port;
                s.cfg.swf_sync_map = swf_sync_map;
                s.cfg.swf_sync_hex = swf_sync_hex;
                s.cfg.swf_sync_perks = swf_sync_perks;
                s.cfg.swf_sync_chase = swf_sync_chase;
                s.cfg.swf_economy_mode = swf_economy_mode;
                s.cfg.swf_party.enabled = swf_party_enabled;
                s.cfg.swf_party_only_in_chase = swf_party_only_in_chase;
                s.cfg.swf_party.scale = swf_party_scale;
                s.cfg.swf_party.opacity = swf_party_opacity;
                if reset_pos {
                    s.cfg.swf_party.x = -1;
                    s.cfg.swf_party.y = -1;
                }
            }
            if overlays_dirty {
                s.overlays_dirty = true;
            }
            if let Some(act) = pending_action {
                match act {
                    SwfUiAction::Leave => {
                        s.swf.leave();
                        s.overlays_dirty = true;
                        action_err = None;
                    }
                    SwfUiAction::CreateRoom => {
                        let nick = sanitize_nick(&s.cfg.swf_nick);
                        let relay = s.cfg.swf_relay_url.clone();
                        match s.swf.create_room(&relay, nick) {
                            Ok(code) => {
                                clipboard_copy = Some((code, true));
                                action_err = None;
                                s.overlays_dirty = true;
                            }
                            Err(e) => action_err = Some(e),
                        }
                    }
                    SwfUiAction::JoinAuto => {
                        let input = s.cfg.swf_last_invite.clone();
                        let relay = s.cfg.swf_relay_url.clone();
                        let nick = sanitize_nick(&s.cfg.swf_nick);
                        match s.swf.join_auto(&input, &relay, nick) {
                            Ok(_) => {
                                action_err = None;
                                s.overlays_dirty = true;
                            }
                            Err(e) => action_err = Some(e),
                        }
                    }
                    SwfUiAction::StartDirectHost { adv_ip } => {
                        let nick = sanitize_nick(&s.cfg.swf_nick);
                        let port = s.cfg.swf_direct_port;
                        match s.swf.start_direct_host("0.0.0.0", &adv_ip, port, nick, None) {
                            Ok(invite) => {
                                clipboard_copy = Some((invite, false));
                                action_err = None;
                                s.overlays_dirty = true;
                            }
                            Err(e) => action_err = Some(e),
                        }
                    }
                    SwfUiAction::SetAdvertisedIp(ip) => {
                        s.swf.set_host_advertised_ip(&ip);
                    }
                }
            }
        }
        if let Some((text, track_code)) = clipboard_copy {
            ctx.copy_text(text.clone());
            ctx.data_mut(|d| {
                if track_code {
                    d.insert_temp(last_copied_code_id, text);
                }
                d.insert_temp(copied_id, Instant::now());
            });
        }
        ctx.data_mut(|d| {
            d.insert_temp(err_id, action_err);
            d.insert_temp(adv_id, show_advanced);
        });
        if changed_cfg {
            self.mark_dirty();
        }
    }
}
