#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod bridge;
mod config;
mod daemon;
mod dsp;
mod eq;
mod hid;
mod ipc;
mod setup;
mod single_instance;

use audio::EndpointInfo;
use eframe::egui;
use ipc::{ChannelEffects, DaemonReply, DaemonState, HidDeviceSnapshot, UiCommand};
use setup::SetupStatus;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tray_icon::Icon;

// Dark-mode surface tokens
const BG_APP: egui::Color32 = egui::Color32::from_rgb(16, 18, 24);
const BG_SIDEBAR: egui::Color32 = egui::Color32::from_rgb(20, 23, 32);
const SURFACE_CARD: egui::Color32 = egui::Color32::from_rgb(23, 26, 35);
const SURFACE_ELEVATED: egui::Color32 = egui::Color32::from_rgb(31, 36, 48);
const BORDER_SUBTLE: egui::Color32 = egui::Color32::from_rgb(44, 50, 66);
const TEXT_PRIMARY: egui::Color32 = egui::Color32::from_rgb(228, 231, 239);
const TEXT_MUTED: egui::Color32 = egui::Color32::from_rgb(142, 149, 165);
const ACCENT_ORANGE: egui::Color32 = egui::Color32::from_rgb(255, 115, 36);

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActiveTab {
    Mixer,
    Effects,
    Devices,
    Setup,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NavIcon {
    Mixer,
    Effects,
    Devices,
    Setup,
}

struct MixerUiApp {
    ipc_port: u16,
    active_tab: ActiveTab,
    fx_channel: String,
    state: DaemonState,
    setup_running: bool,
    setup_result: Arc<Mutex<Option<Result<(), String>>>>,
    last_refresh: Instant,
    error: Option<String>,
    theme_applied: bool,
    autostart: bool,
}

impl MixerUiApp {
    fn new(ipc_port: u16) -> Self {
        let state = match ipc::send_request(ipc_port, &UiCommand::GetState) {
            Ok(DaemonReply::State(s)) => s,
            _ => DaemonState {
                channels: Vec::new(),
                endpoints: Vec::new(),
                hid_devices: Vec::new(),
                setup_status: SetupStatus {
                    has_game_cable: false,
                    has_chat_cable: false,
                    has_duplicate_pin: false,
                    game_renamed: false,
                    chat_renamed: false,
                    has_sonar: false,
                },
                chatmix: 0.0,
                kb_target: "master".into(),
                battery_pct: None,
                arctis_sidetone: 0.35,
                aerox_dpi: 1600,
                aerox_polling_hz: 1000,
            },
        };
        let initial_tab = if state.setup_status.is_ready() {
            ActiveTab::Mixer
        } else {
            ActiveTab::Setup
        };

        let autostart = if !state.setup_status.is_ready() && !setup::is_installed_in_app_dir() {
            true
        } else {
            setup::is_autostart_enabled()
        };

        Self {
            ipc_port,
            active_tab: initial_tab,
            fx_channel: "game".into(),
            state,
            setup_running: false,
            setup_result: Arc::new(Mutex::new(None)),
            last_refresh: Instant::now(),
            error: None,
            theme_applied: false,
            autostart,
        }
    }

    fn send(&mut self, cmd: UiCommand) {
        if let Err(e) = ipc::send_request(self.ipc_port, &cmd) {
            self.error = Some(e);
        }
    }

    fn poll_state(&mut self) {
        if let Ok(DaemonReply::State(s)) = ipc::send_request(self.ipc_port, &UiCommand::GetState) {
            self.state = s;
        }
    }
}

impl eframe::App for MixerUiApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        if !self.theme_applied {
            apply_dark_theme(&ctx);
            self.theme_applied = true;
        }

        if self.last_refresh.elapsed() >= Duration::from_millis(80) {
            self.poll_state();
            self.last_refresh = Instant::now();
        }
        ctx.request_repaint_after(Duration::from_millis(80));

        // Left GG-style Navigation Sidebar
        egui::Panel::left("sidebar")
            .exact_size(76.0)
            .resizable(false)
            .frame(
                egui::Frame::NONE
                    .fill(BG_SIDEBAR)
                    .stroke(egui::Stroke::new(1.0, BORDER_SUBTLE))
                    .inner_margin(egui::Margin::symmetric(6, 12)),
            )
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    if sidebar_nav_button(
                        ui,
                        "Mixer",
                        NavIcon::Mixer,
                        self.active_tab == ActiveTab::Mixer,
                    ) {
                        self.active_tab = ActiveTab::Mixer;
                    }
                    ui.add_space(6.0);
                    if sidebar_nav_button(
                        ui,
                        "Effects",
                        NavIcon::Effects,
                        self.active_tab == ActiveTab::Effects,
                    ) {
                        self.active_tab = ActiveTab::Effects;
                    }
                    ui.add_space(6.0);
                    if sidebar_nav_button(
                        ui,
                        "Devices",
                        NavIcon::Devices,
                        self.active_tab == ActiveTab::Devices,
                    ) {
                        self.active_tab = ActiveTab::Devices;
                    }
                    ui.add_space(6.0);
                    if sidebar_nav_button(
                        ui,
                        "Setup",
                        NavIcon::Setup,
                        self.active_tab == ActiveTab::Setup,
                    ) {
                        self.active_tab = ActiveTab::Setup;
                    }

                    ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(concat!("v", env!("CARGO_PKG_VERSION")))
                                .small()
                                .color(TEXT_MUTED),
                        );
                    });
                });
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::central_panel(ui.style())
                    .fill(BG_APP)
                    .inner_margin(16.0),
            )
            .show(ui, |ui| {
                // Top Header Bar
                ui.horizontal(|ui| {
                    let page_title = match self.active_tab {
                        ActiveTab::Mixer => "MIXER",
                        ActiveTab::Effects => "EFFECTS",
                        ActiveTab::Devices => "DEVICES",
                        ActiveTab::Setup => "SETUP",
                    };
                    ui.label(
                        egui::RichText::new(page_title)
                            .size(16.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(6.0);

                    let vb_count = self
                        .state
                        .endpoints
                        .iter()
                        .filter(|e| e.is_virtual && !e.is_sonar && e.flow == "Render")
                        .count();
                    let badge_txt = if vb_count > 0 {
                        format!("VB-Audio Virtual • {vb_count} channels")
                    } else {
                        let sonar_count = self
                            .state
                            .endpoints
                            .iter()
                            .filter(|e| e.is_sonar)
                            .count();
                        format!("Sonar VAD: {sonar_count} endpoints")
                    };
                    badge(ui, &badge_txt, egui::Color32::from_rgb(52, 199, 155));

                    if let Some(bat) = self.state.battery_pct {
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(format!("Battery: {bat}%"))
                                .small()
                                .color(TEXT_MUTED),
                        );
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.active_tab == ActiveTab::Mixer {
                            let kb_label = match self.state.kb_target.as_str() {
                                "game" => "Game",
                                "chat" => "Chat",
                                _ => "Master",
                            };
                            let mut kb_changed = false;
                            egui::ComboBox::from_id_salt("kb_target")
                                .width(84.0)
                                .selected_text(kb_label)
                                .show_ui(ui, |ui| {
                                    for (val, lbl) in
                                        [("master", "Master"), ("game", "Game"), ("chat", "Chat")]
                                    {
                                        if ui
                                            .selectable_value(
                                                &mut self.state.kb_target,
                                                val.to_string(),
                                                lbl,
                                            )
                                            .changed()
                                        {
                                            kb_changed = true;
                                        }
                                    }
                                });
                            ui.label(egui::RichText::new("Vol Keys:").small().color(TEXT_MUTED));
                            if kb_changed {
                                let tgt = self.state.kb_target.clone();
                                self.send(UiCommand::SetKbTarget { target: tgt });
                            }
                        }
                    });
                });

                if let Some(err) = &self.error {
                    ui.add_space(6.0);
                    ui.colored_label(egui::Color32::from_rgb(240, 100, 100), err);
                }

                ui.add_space(12.0);

                if self.setup_running {
                    let finished = self
                        .setup_result
                        .lock()
                        .ok()
                        .and_then(|mut g| g.take());
                    if let Some(res) = finished {
                        self.setup_running = false;
                        match res {
                            Ok(()) => {
                                self.send(UiCommand::RefreshAfterSetup);
                                self.poll_state();
                                self.autostart = setup::is_autostart_enabled();
                                if self.state.setup_status.is_ready() {
                                    self.active_tab = ActiveTab::Mixer;
                                }
                                self.error = None;
                            }
                            Err(e) => self.error = Some(e),
                        }
                    }
                }

                if self.active_tab == ActiveTab::Effects {
                    self.draw_effects_view(ui);
                    return;
                }
                if self.active_tab == ActiveTab::Devices {
                    self.draw_devices_view(ui);
                    return;
                }
                if self.active_tab == ActiveTab::Setup {
                    self.draw_setup_view(ui, &ctx);
                    return;
                }

                let eq_presets = [
                    "Flat",
                    "Music: Deep",
                    "Clarity",
                    "FPS Footsteps",
                    "Broadcast Mic",
                ];

                let endpoints_snapshot = self.state.endpoints.clone();
                let mut pending_cmds: Vec<UiCommand> = Vec::new();
                let num_cols = self.state.channels.len().max(1);

                let gap = 12.0;
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(gap, gap);

                    let card_h = (ui.available_height() - 52.0).max(320.0);
                    let slider_h = (card_h - 210.0).clamp(115.0, 165.0);

                    ui.columns(num_cols, |cols| {
                        for idx in 0..self.state.channels.len() {
                            let ch = &mut self.state.channels[idx];
                            let accent = channel_accent(&ch.id);
                            let col = &mut cols[idx];
                            egui::Frame::NONE
                                .fill(SURFACE_CARD)
                                .stroke(egui::Stroke::new(1.0, BORDER_SUBTLE))
                                .corner_radius(8.0)
                                .inner_margin(12.0)
                                .show(col, |ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
                                    ui.set_min_height((card_h - 24.0).max(296.0));

                                ui.horizontal(|ui| {
                                    let (bar_rect, _) = ui.allocate_exact_size(
                                        egui::vec2(4.0, 16.0),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().rect_filled(bar_rect, 2.0, accent);
                                    ui.label(
                                        egui::RichText::new(&ch.title)
                                            .size(14.0)
                                            .strong()
                                            .color(TEXT_PRIMARY),
                                    );
                                    if !ch.is_master && ch.effects.any_active() {
                                        badge(ui, "FX", ACCENT_ORANGE);
                                    }
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if !ch.is_master {
                                                let lbl = if ch.enabled { "ON" } else { "OFF" };
                                                if ui
                                                    .selectable_label(ch.enabled, lbl)
                                                    .clicked()
                                                {
                                                    ch.enabled = !ch.enabled;
                                                    pending_cmds.push(UiCommand::SetEnabled {
                                                        id: ch.id.clone(),
                                                        enabled: ch.enabled,
                                                    });
                                                }
                                            }
                                        },
                                    );
                                });

                                ui.add_space(8.0);

                                ui.allocate_ui(egui::vec2(ui.available_width(), 90.0), |ui| {
                                    ui.set_min_height(90.0);

                                    ui.label(egui::RichText::new("PRESET").small().color(TEXT_MUTED));
                                    egui::ComboBox::from_id_salt(format!("eq_{}", ch.id))
                                        .width(ui.available_width())
                                        .truncate()
                                        .selected_text(&ch.eq_preset)
                                        .show_ui(ui, |ui| {
                                            for p in eq_presets {
                                                if ui
                                                    .selectable_value(
                                                        &mut ch.eq_preset,
                                                        p.to_string(),
                                                        p,
                                                    )
                                                    .changed()
                                                {
                                                    pending_cmds.push(UiCommand::SetPreset {
                                                        id: ch.id.clone(),
                                                        preset: p.to_string(),
                                                    });
                                                }
                                            }
                                        });

                                    ui.add_space(6.0);

                                    if ch.is_master {
                                        ui.label(
                                            egui::RichText::new("SCOPE").small().color(TEXT_MUTED),
                                        );
                                        ui.label(
                                            egui::RichText::new("All Playback Channels")
                                                .small()
                                                .color(TEXT_PRIMARY),
                                        );
                                    } else if ch.is_capture {
                                        let mut route_changed = false;
                                        ui.label(
                                            egui::RichText::new("INPUT MIC")
                                                .small()
                                                .color(TEXT_MUTED),
                                        );
                                        let src_label = endpoint_short_name(
                                            &endpoints_snapshot,
                                            ch.source_endpoint_id.as_deref(),
                                            "Select mic...",
                                        );
                                        egui::ComboBox::from_id_salt(format!("src_{}", ch.id))
                                            .width(ui.available_width())
                                            .truncate()
                                            .selected_text(src_label)
                                            .show_ui(ui, |ui| {
                                                for ep in endpoints_snapshot
                                                    .iter()
                                                    .filter(|e| e.flow == "Capture" && !e.is_virtual)
                                                {
                                                    let short = shorten_device_name(&ep.name);
                                                    if ui
                                                        .selectable_value(
                                                            &mut ch.source_endpoint_id,
                                                            Some(ep.id.clone()),
                                                            short,
                                                        )
                                                        .changed()
                                                    {
                                                        route_changed = true;
                                                    }
                                                }
                                            });
                                        if route_changed {
                                            pending_cmds.push(UiCommand::SetRoute {
                                                id: ch.id.clone(),
                                                source_id: ch.source_endpoint_id.clone(),
                                                target_id: None,
                                            });
                                        }
                                    } else {
                                        let mut route_changed = false;
                                        ui.label(
                                            egui::RichText::new("OUTPUT DEVICE")
                                                .small()
                                                .color(TEXT_MUTED),
                                        );
                                        let tgt_label = endpoint_short_name(
                                            &endpoints_snapshot,
                                            ch.target_endpoint_id.as_deref(),
                                            "Select output...",
                                        );
                                        egui::ComboBox::from_id_salt(format!("tgt_{}", ch.id))
                                            .width(ui.available_width())
                                            .truncate()
                                            .selected_text(tgt_label)
                                            .show_ui(ui, |ui| {
                                                for ep in endpoints_snapshot
                                                    .iter()
                                                    .filter(|e| e.flow == "Render" && !e.is_virtual)
                                                {
                                                    let short = shorten_device_name(&ep.name);
                                                    if ui
                                                        .selectable_value(
                                                            &mut ch.target_endpoint_id,
                                                            Some(ep.id.clone()),
                                                            short,
                                                        )
                                                        .changed()
                                                    {
                                                        route_changed = true;
                                                    }
                                                }
                                            });
                                        if route_changed {
                                            pending_cmds.push(UiCommand::SetRoute {
                                                id: ch.id.clone(),
                                                source_id: None,
                                                target_id: ch.target_endpoint_id.clone(),
                                            });
                                        }
                                    }
                                });

                                    ui.add_space(10.0);

                                    let row_w = ui.available_width();
                                ui.allocate_ui_with_layout(
                                    egui::vec2(row_w, slider_h),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        let group_w = 38.0;
                                        ui.add_space(((row_w - group_w) * 0.5).max(0.0));
                                        ui.scope(|ui| {
                                            ui.style_mut().spacing.slider_width = slider_h;
                                            let mut vol = ch.volume;
                                            let resp = ui.add_enabled(
                                                ch.enabled && !ch.muted,
                                                egui::Slider::new(&mut vol, 0.0..=1.0)
                                                    .vertical()
                                                    .show_value(false),
                                            );
                                            if resp.changed() {
                                                ch.volume = vol;
                                                pending_cmds.push(UiCommand::SetVolume {
                                                    id: ch.id.clone(),
                                                    volume: vol,
                                                });
                                            }
                                        });

                                        ui.add_space(6.0);

                                        let (vu_rect, _) = ui.allocate_exact_size(
                                            egui::vec2(8.0, slider_h),
                                            egui::Sense::hover(),
                                        );
                                        ui.painter().rect_filled(
                                            vu_rect,
                                            3.0,
                                            SURFACE_ELEVATED,
                                        );
                                        let h = vu_rect.height() * ch.peak.clamp(0.0, 1.0);
                                        let fill = egui::Rect::from_min_max(
                                            egui::pos2(vu_rect.min.x, vu_rect.max.y - h),
                                            vu_rect.max,
                                        );
                                        ui.painter().rect_filled(fill, 3.0, accent);
                                    },
                                );

                                ui.add_space(6.0);
                                ui.vertical_centered(|ui| {
                                    let vol_txt = if ch.muted {
                                        "MUTED".to_string()
                                    } else {
                                        format!("{}%", (ch.volume * 100.0).round() as u32)
                                    };
                                    ui.label(
                                        egui::RichText::new(vol_txt).strong().color(TEXT_PRIMARY),
                                    );
                                    let mute_lbl = if ch.muted { "Unmute" } else { "Mute" };
                                    if ui.selectable_label(ch.muted, mute_lbl).clicked() {
                                        ch.muted = !ch.muted;
                                        pending_cmds.push(UiCommand::SetMute {
                                            id: ch.id.clone(),
                                            muted: ch.muted,
                                        });
                                    }
                                    ui.add_space(4.0);
                                    ui.label(
                                        egui::RichText::new(&ch.bridge_status)
                                            .small()
                                            .color(TEXT_MUTED),
                                    );
                                });
                            });
                        }
                    });

                    // Bottom ChatMix Bar
                    egui::Frame::NONE
                        .fill(SURFACE_CARD)
                        .stroke(egui::Stroke::new(1.0, BORDER_SUBTLE))
                        .corner_radius(8.0)
                        .inner_margin(egui::Margin::symmetric(14, 8))
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new("CHATMIX")
                                        .strong()
                                        .color(TEXT_PRIMARY),
                                );
                                ui.add_space(12.0);
                                ui.label(
                                    egui::RichText::new("Game")
                                        .small()
                                        .color(egui::Color32::from_rgb(52, 199, 155)),
                                );
                                if ui
                                    .add(
                                        egui::Slider::new(&mut self.state.chatmix, -1.0..=1.0)
                                            .show_value(false),
                                    )
                                    .changed()
                                {
                                    pending_cmds.push(UiCommand::SetChatMix {
                                        chatmix: self.state.chatmix,
                                    });
                                }
                                ui.label(
                                    egui::RichText::new("Chat")
                                        .small()
                                        .color(egui::Color32::from_rgb(77, 166, 247)),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let pct = (self.state.chatmix * 100.0).round() as i32;
                                        ui.label(
                                            egui::RichText::new(format!("{pct:+}%"))
                                                .small()
                                                .color(TEXT_MUTED),
                                        );
                                    },
                                );
                            });
                        });
                });

                for cmd in pending_cmds {
                    self.send(cmd);
                }
            });
    }
}

impl MixerUiApp {
    fn draw_setup_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        egui::Frame::NONE
            .fill(SURFACE_CARD)
            .stroke(egui::Stroke::new(1.0, BORDER_SUBTLE))
            .corner_radius(8.0)
            .inner_margin(16.0)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(
                    egui::RichText::new("VIRTUAL AUDIO DRIVER SETUP")
                        .size(15.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(
                        "Installs VB-Audio Hi-Fi Cable + Virtual Cable (signed), renames them to RSS Game / RSS Chat, hides duplicate pins, and sets Windows defaults.",
                    )
                    .small()
                    .color(TEXT_MUTED),
                );
                ui.add_space(14.0);

                setup_row(
                    ui,
                    "Channel 1: RSS Game (VB-Audio Hi-Fi Cable)",
                    self.state.setup_status.has_game_cable,
                    self.state.setup_status.game_renamed,
                );
                ui.add_space(8.0);
                setup_row(
                    ui,
                    "Channel 2: RSS Chat (VB-Audio Virtual Cable)",
                    self.state.setup_status.has_chat_cable,
                    self.state.setup_status.chat_renamed,
                );
                ui.add_space(8.0);
                setup_row(
                    ui,
                    "Clean Endpoint List (duplicate CABLE Input hidden)",
                    self.state.setup_status.is_ready(),
                    !self.state.setup_status.has_duplicate_pin,
                );
                ui.add_space(8.0);
                let installed = setup::is_installed_in_app_dir();
                let up_to_date = setup::is_installed_binary_current();
                setup_row(
                    ui,
                    if installed && !up_to_date {
                        "Installed to %LOCALAPPDATA%\\Programs\\RustySteel (outdated binary)"
                    } else {
                        "Installed to %LOCALAPPDATA%\\Programs\\RustySteel + Start Menu"
                    },
                    installed,
                    up_to_date,
                );

                ui.add_space(12.0);
                if self.state.setup_status.has_sonar {
                    ui.colored_label(
                        egui::Color32::from_rgb(240, 120, 90),
                        "SteelSeries Sonar detected! Uninstall SteelSeries GG first — Rusty Steel replaces Sonar completely, and running both causes default-device & ChatMix conflicts.",
                    );
                    ui.add_space(8.0);
                }

                if ui
                    .checkbox(&mut self.autostart, "Start with Windows (HKCU Run)")
                    .changed()
                {
                    if let Err(e) = setup::set_autostart_enabled(self.autostart) {
                        self.error = Some(e);
                        self.autostart = setup::is_autostart_enabled();
                    } else {
                        self.error = None;
                    }
                }

                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    let btn_label = if self.setup_running {
                        "Working..."
                    } else if !self.state.setup_status.is_ready() {
                        "Install & Configure Drivers (Admin)"
                    } else if !self.state.setup_status.is_fully_configured() {
                        "Apply Names & Hide Duplicate (Admin)"
                    } else {
                        "Re-apply Configuration (Admin)"
                    };

                    let btn = egui::Button::new(
                        egui::RichText::new(btn_label)
                            .strong()
                            .color(egui::Color32::WHITE),
                    )
                    .fill(ACCENT_ORANGE)
                    .min_size(egui::vec2(250.0, 34.0));

                    let can_install = !self.setup_running && !self.state.setup_status.has_sonar;
                    if ui.add_enabled(can_install, btn).clicked() {
                        self.setup_running = true;
                        let res_arc = Arc::clone(&self.setup_result);
                        let ctx_clone = ctx.clone();
                        let want_autostart = self.autostart;
                        std::thread::spawn(move || {
                            let res = setup::ensure_installed_and_shortcut()
                                .and_then(|_| setup::set_autostart_enabled(want_autostart))
                                .and_then(|_| setup::run_elevated_setup());
                            if let Ok(mut g) = res_arc.lock() {
                                *g = Some(res);
                            }
                            ctx_clone.request_repaint();
                        });
                    }

                    if installed && !up_to_date {
                        ui.add_space(8.0);
                        let upd_btn = egui::Button::new(
                            egui::RichText::new("Update Installed App")
                                .strong()
                                .color(egui::Color32::WHITE),
                        )
                        .fill(egui::Color32::from_rgb(52, 140, 220))
                        .min_size(egui::vec2(180.0, 34.0));

                        if ui.add_enabled(!self.setup_running, upd_btn).clicked() {
                            self.setup_running = true;
                            let res_arc = Arc::clone(&self.setup_result);
                            let ctx_clone = ctx.clone();
                            let want_autostart = self.autostart;
                            std::thread::spawn(move || {
                                let res = setup::ensure_installed_and_shortcut()
                                    .and_then(|_| setup::set_autostart_enabled(want_autostart));
                                if let Ok(mut g) = res_arc.lock() {
                                    *g = Some(res);
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                    }

                    let has_any_driver = self.state.setup_status.has_game_cable
                        || self.state.setup_status.has_chat_cable;
                    if has_any_driver {
                        ui.add_space(8.0);
                        let uninst_btn = egui::Button::new(
                            egui::RichText::new("Uninstall Drivers (Admin)")
                                .color(egui::Color32::from_rgb(240, 110, 110)),
                        )
                        .fill(SURFACE_ELEVATED)
                        .stroke(egui::Stroke::new(1.0, BORDER_SUBTLE))
                        .min_size(egui::vec2(190.0, 34.0));

                        if ui.add_enabled(!self.setup_running, uninst_btn).clicked() {
                            self.setup_running = true;
                            let res_arc = Arc::clone(&self.setup_result);
                            let ctx_clone = ctx.clone();
                            std::thread::spawn(move || {
                                let res = setup::run_elevated_uninstall();
                                if let Ok(mut g) = res_arc.lock() {
                                    *g = Some(res);
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                    }
                });
            });
    }

    fn draw_hid_device_card(&mut self, ui: &mut egui::Ui, dev: &HidDeviceSnapshot, pref_changed: &mut bool) {
        egui::Frame::NONE
            .fill(SURFACE_CARD)
            .stroke(egui::Stroke::new(1.0, BORDER_SUBTLE))
            .corner_radius(8.0)
            .inner_margin(14.0)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
                ui.set_min_width(ui.available_width());
                ui.set_min_height(132.0);

                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(&dev.name)
                            .size(15.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        badge(ui, &format!("HID {:04X}:{:04X}", dev.vid, dev.pid), ACCENT_ORANGE);
                    });
                });

                match dev.kind.as_str() {
                    "headset" => {
                        let sub = if dev.supports_battery {
                            "Headset • ChatMix Wheel • USB Dongle"
                        } else {
                            "SteelSeries Headset • USB HID"
                        };
                        ui.label(egui::RichText::new(sub).small().color(TEXT_MUTED));
                        ui.add_space(6.0);
                        if dev.supports_battery {
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new("Mic Sidetone:").color(TEXT_PRIMARY))
                                    .on_hover_text("Hear your own microphone in the headset (preview — HID write not wired yet)");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut self.state.arctis_sidetone, 0.0..=1.0)
                                            .show_value(false),
                                    )
                                    .changed()
                                {
                                    *pref_changed = true;
                                }
                                ui.label(format!(
                                    "{}%",
                                    (self.state.arctis_sidetone * 100.0).round() as u32
                                ));
                            });
                            ui.label(
                                egui::RichText::new("Hear your own mic in headset (UI preview)")
                                    .small()
                                    .color(TEXT_MUTED),
                            );
                            let bat_txt = match self.state.battery_pct {
                                Some(b) => format!("Battery: {b}% • ChatMix live"),
                                None => "Headset asleep / disconnected".to_string(),
                            };
                            ui.label(egui::RichText::new(bat_txt).small().color(TEXT_MUTED));
                        } else {
                            ui.label(
                                egui::RichText::new("Connected (battery/ChatMix telemetry not mapped for this PID)")
                                    .small()
                                    .color(TEXT_MUTED),
                            );
                        }
                    }
                    "mouse" => {
                        ui.label(
                            egui::RichText::new("Mouse • Onboard Profile • USB HID")
                                .small()
                                .color(TEXT_MUTED),
                        );
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("DPI:").color(TEXT_PRIMARY));
                            for dpi in [800u32, 1600, 3200] {
                                if ui
                                    .selectable_label(self.state.aerox_dpi == dpi, format!("{dpi}"))
                                    .clicked()
                                {
                                    self.state.aerox_dpi = dpi;
                                    *pref_changed = true;
                                }
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("Polling:").color(TEXT_PRIMARY));
                            for hz in [250u32, 500, 1000] {
                                if ui
                                    .selectable_label(
                                        self.state.aerox_polling_hz == hz,
                                        format!("{hz} Hz"),
                                    )
                                    .clicked()
                                {
                                    self.state.aerox_polling_hz = hz;
                                    *pref_changed = true;
                                }
                            }
                        });
                    }
                    _ => {
                        ui.label(
                            egui::RichText::new("SteelSeries USB HID Device")
                                .small()
                                .color(TEXT_MUTED),
                        );
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new("Connected").small().color(TEXT_MUTED));
                    }
                }
            });
    }

    fn draw_devices_view(&mut self, ui: &mut egui::Ui) {
        let mut pref_changed = false;
        let gap = 12.0;
        let devices = self.state.hid_devices.clone();

        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(gap, gap);

            if devices.is_empty() {
                egui::Frame::NONE
                    .fill(SURFACE_CARD)
                    .stroke(egui::Stroke::new(1.0, BORDER_SUBTLE))
                    .corner_radius(8.0)
                    .inner_margin(14.0)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
                        ui.set_min_width(ui.available_width());
                        ui.set_min_height(88.0);
                        ui.label(
                            egui::RichText::new("No SteelSeries HID devices detected")
                                .size(15.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.label(
                            egui::RichText::new(
                                "Connect a SteelSeries headset or mouse (USB VID 1038) for battery & ChatMix telemetry. The audio mixer works with any audio device.",
                            )
                            .small()
                            .color(TEXT_MUTED),
                        );
                    });
            } else {
                for pair in devices.chunks(2) {
                    if pair.len() == 1 {
                        self.draw_hid_device_card(ui, &pair[0], &mut pref_changed);
                    } else {
                        ui.columns(2, |cols| {
                            self.draw_hid_device_card(&mut cols[0], &pair[0], &mut pref_changed);
                            self.draw_hid_device_card(&mut cols[1], &pair[1], &mut pref_changed);
                        });
                    }
                }
            }

            if pref_changed {
                self.send(UiCommand::SetDevicePref {
                    sidetone: self.state.arctis_sidetone,
                    dpi: self.state.aerox_dpi,
                    polling_hz: self.state.aerox_polling_hz,
                });
            }

            let avail_w = ui.available_width();
            let avail_h = ui.available_height().max(80.0);
            egui::Frame::NONE
                .fill(SURFACE_CARD)
                .stroke(egui::Stroke::new(1.0, BORDER_SUBTLE))
                .corner_radius(8.0)
                .inner_margin(14.0)
                .show(ui, |ui| {
                    ui.set_width((avail_w - 28.0).max(100.0));
                    ui.set_height((avail_h - 28.0).max(52.0));
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.label(
                        egui::RichText::new("AUDIO ENDPOINTS")
                            .small()
                            .strong()
                            .color(TEXT_MUTED),
                    );
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for ep in &self.state.endpoints {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(format!("[{}]", ep.flow))
                                            .small()
                                            .color(egui::Color32::from_rgb(77, 166, 247)),
                                    );
                                    ui.label(
                                        egui::RichText::new(shorten_device_name(&ep.name))
                                            .color(TEXT_PRIMARY),
                                    );
                                });
                            }
                        });
                });
        });
    }

    fn draw_effects_view(&mut self, ui: &mut egui::Ui) {
        let gap = 12.0;
        let mut changed_fx: Option<(String, ChannelEffects)> = None;

        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(gap, gap);

            // Channel selector bar
            egui::Frame::NONE
                .fill(SURFACE_CARD)
                .stroke(egui::Stroke::new(1.0, BORDER_SUBTLE))
                .corner_radius(8.0)
                .inner_margin(egui::Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("CHANNEL:").small().color(TEXT_MUTED));
                        for (id, label) in [("game", "GAME"), ("chat", "CHAT"), ("mic", "MIC")] {
                            let active = self.fx_channel == id;
                            let has_fx = self
                                .state
                                .channels
                                .iter()
                                .find(|c| c.id == id)
                                .map(|c| c.effects.any_active())
                                .unwrap_or(false);
                            let txt = if has_fx {
                                format!("{label} • FX")
                            } else {
                                label.to_string()
                            };
                            if ui.selectable_label(active, txt).clicked() {
                                self.fx_channel = id.to_string();
                            }
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Reset Channel FX").clicked() {
                                if let Some(ch) = self
                                    .state
                                    .channels
                                    .iter_mut()
                                    .find(|c| c.id == self.fx_channel)
                                {
                                    ch.effects = ChannelEffects::default();
                                    changed_fx = Some((ch.id.clone(), ch.effects.clone()));
                                }
                            }
                        });
                    });
                });

            let Some(ch) = self
                .state
                .channels
                .iter_mut()
                .find(|c| c.id == self.fx_channel)
            else {
                return;
            };
            let fx = &mut ch.effects;
            let mut dirty = false;
            let card_h = (ui.available_height() - 28.0).max(260.0);

            ui.columns(2, |cols| {
                // Left column: Tone & Dynamics
                egui::Frame::NONE
                    .fill(SURFACE_CARD)
                    .stroke(egui::Stroke::new(1.0, BORDER_SUBTLE))
                    .corner_radius(8.0)
                    .inner_margin(14.0)
                    .show(&mut cols[0], |ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                        ui.set_min_height(card_h);
                        ui.label(
                            egui::RichText::new("TONE & DYNAMICS")
                                .small()
                                .strong()
                                .color(TEXT_MUTED),
                        );

                        dirty |= ui
                            .checkbox(&mut fx.compressor, "Smart Volume / Compressor (4:1)")
                            .changed();
                        dirty |= ui
                            .checkbox(&mut fx.limiter, "Brickwall Limiter (-0.5 dB ceiling)")
                            .changed();
                        dirty |= ui
                            .checkbox(&mut fx.noise_gate, "Noise Gate (-45 dB threshold)")
                            .changed();
                        dirty |= ui
                            .checkbox(&mut fx.low_cut, "Low-Cut Filter (85 Hz HPF)")
                            .changed();
                        dirty |= ui
                            .checkbox(&mut fx.crossfeed, "Headphone Binaural Crossfeed")
                            .changed();

                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("Bass Boost:").color(TEXT_PRIMARY));
                            dirty |= ui
                                .add(egui::Slider::new(&mut fx.bass_boost, 0.0..=1.0).show_value(false))
                                .changed();
                            ui.label(format!("+{} dB", (fx.bass_boost * 9.0).round() as u32));
                        });

                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("Stereo Width:").color(TEXT_PRIMARY));
                            dirty |= ui
                                .add(egui::Slider::new(&mut fx.stereo_width, 0.0..=2.0).show_value(false))
                                .changed();
                            ui.label(format!("{}%", (fx.stereo_width * 100.0).round() as u32));
                        });
                    });

                // Right column: Fun & Space FX
                egui::Frame::NONE
                    .fill(SURFACE_CARD)
                    .stroke(egui::Stroke::new(1.0, BORDER_SUBTLE))
                    .corner_radius(8.0)
                    .inner_margin(14.0)
                    .show(&mut cols[1], |ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                        ui.set_min_height(card_h);
                        ui.label(
                            egui::RichText::new("FUN & SPACE FX")
                                .small()
                                .strong()
                                .color(TEXT_MUTED),
                        );

                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("Reverb:").color(TEXT_PRIMARY));
                            dirty |= ui
                                .add(egui::Slider::new(&mut fx.reverb, 0.0..=1.0).show_value(false))
                                .changed();
                            ui.label(format!("{}%", (fx.reverb * 100.0).round() as u32));
                        });

                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("Echo / Delay:").color(TEXT_PRIMARY));
                            dirty |= ui
                                .add(egui::Slider::new(&mut fx.echo, 0.0..=1.0).show_value(false))
                                .changed();
                            ui.label(format!("{}%", (fx.echo * 100.0).round() as u32));
                        });

                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("Robot Voice:").color(TEXT_PRIMARY));
                            dirty |= ui
                                .add(egui::Slider::new(&mut fx.robot, 0.0..=1.0).show_value(false))
                                .changed();
                            ui.label(format!("{}%", (fx.robot * 100.0).round() as u32));
                        });

                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("Pitch Shift:").color(TEXT_PRIMARY));
                            dirty |= ui
                                .add(egui::Slider::new(&mut fx.pitch, -1.0..=1.0).show_value(false))
                                .changed();
                            ui.label(format!("{:+}%", (fx.pitch * 100.0).round() as i32));
                        });

                        dirty |= ui
                            .checkbox(&mut fx.radio, "Walkie-Talkie / Radio (360-2700 Hz)")
                            .changed();

                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new("QUICK PRESETS")
                                .small()
                                .strong()
                                .color(TEXT_MUTED),
                        );
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("Clear").clicked() {
                                *fx = ChannelEffects::default();
                                dirty = true;
                            }
                            if ui.button("Concert Hall").clicked() {
                                *fx = ChannelEffects {
                                    reverb: 0.65,
                                    stereo_width: 1.25,
                                    ..Default::default()
                                };
                                dirty = true;
                            }
                            if ui.button("Robot").clicked() {
                                *fx = ChannelEffects {
                                    robot: 0.85,
                                    reverb: 0.25,
                                    ..Default::default()
                                };
                                dirty = true;
                            }
                            if ui.button("Radio").clicked() {
                                *fx = ChannelEffects {
                                    radio: true,
                                    compressor: true,
                                    ..Default::default()
                                };
                                dirty = true;
                            }
                            if ui.button("Deep Voice").clicked() {
                                *fx = ChannelEffects {
                                    pitch: -0.65,
                                    ..Default::default()
                                };
                                dirty = true;
                            }
                            if ui.button("Chipmunk").clicked() {
                                *fx = ChannelEffects {
                                    pitch: 0.70,
                                    ..Default::default()
                                };
                                dirty = true;
                            }
                        });
                    });
            });

            if dirty {
                changed_fx = Some((ch.id.clone(), ch.effects.clone()));
            }
        });

        if let Some((id, effects)) = changed_fx {
            self.send(UiCommand::SetEffects { id, effects });
        }
    }
}

fn channel_accent(id: &str) -> egui::Color32 {
    match id {
        "master" => egui::Color32::from_rgb(140, 135, 245),
        "game" => egui::Color32::from_rgb(52, 199, 155),
        "chat" => egui::Color32::from_rgb(77, 166, 247),
        _ => egui::Color32::from_rgb(240, 168, 72),
    }
}

fn sidebar_nav_button(ui: &mut egui::Ui, label: &str, icon: NavIcon, active: bool) -> bool {
    let size = egui::vec2(62.0, 56.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());

    let bg = if active {
        SURFACE_ELEVATED
    } else if response.hovered() {
        SURFACE_CARD
    } else {
        egui::Color32::TRANSPARENT
    };

    ui.painter().rect_filled(rect, 6.0, bg);

    if active {
        let bar = egui::Rect::from_min_max(rect.min, egui::pos2(rect.min.x + 3.0, rect.max.y));
        ui.painter().rect_filled(bar, 2.0, ACCENT_ORANGE);
    }

    let fg = if active { TEXT_PRIMARY } else { TEXT_MUTED };
    let center = egui::pos2(rect.center().x, rect.min.y + 21.0);
    match icon {
        NavIcon::Mixer => {
            for (dx, h) in [(-7.0, 10.0), (0.0, 16.0), (7.0, 12.0)] {
                let b = egui::Rect::from_center_size(
                    egui::pos2(center.x + dx, center.y + (16.0 - h) * 0.2),
                    egui::vec2(3.0, h),
                );
                ui.painter().rect_filled(b, 1.0, fg);
            }
        }
        NavIcon::Effects => {
            for (dx, h) in [(-8.0, 6.0), (-3.0, 14.0), (2.0, 10.0), (7.0, 16.0)] {
                let b = egui::Rect::from_center_size(
                    egui::pos2(center.x + dx, center.y),
                    egui::vec2(2.6, h),
                );
                ui.painter().rect_filled(b, 1.3, fg);
            }
        }
        NavIcon::Devices => {
            let box_r = egui::Rect::from_center_size(center, egui::vec2(13.0, 13.0));
            ui.painter()
                .rect_stroke(box_r, 2.0, egui::Stroke::new(1.6, fg), egui::StrokeKind::Inside);
            let inner = egui::Rect::from_center_size(center, egui::vec2(5.0, 5.0));
            ui.painter().rect_filled(inner, 1.0, fg);
        }
        NavIcon::Setup => {
            for (dy, kx) in [(-4.0, 4.0), (4.0, -4.0)] {
                let track = egui::Rect::from_center_size(
                    egui::pos2(center.x, center.y + dy),
                    egui::vec2(16.0, 2.0),
                );
                ui.painter().rect_filled(track, 1.0, fg);
                ui.painter()
                    .circle_filled(egui::pos2(center.x + kx, center.y + dy), 3.0, fg);
            }
        }
    }

    ui.painter().text(
        egui::pos2(rect.center().x, rect.max.y - 12.0),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(11.0),
        fg,
    );

    response.clicked()
}

fn setup_row(ui: &mut egui::Ui, label: &str, installed: bool, configured: bool) {
    egui::Frame::NONE
        .fill(SURFACE_ELEVATED)
        .corner_radius(6.0)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(label).color(TEXT_PRIMARY));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !installed {
                        badge(ui, "Missing", egui::Color32::from_rgb(240, 100, 100));
                    } else if !configured {
                        badge(ui, "Needs Config", ACCENT_ORANGE);
                    } else {
                        badge(ui, "Ready", egui::Color32::from_rgb(52, 199, 155));
                    }
                });
            });
        });
}

fn badge(ui: &mut egui::Ui, text: &str, color: egui::Color32) {
    egui::Frame::NONE
        .fill(SURFACE_ELEVATED)
        .stroke(egui::Stroke::new(1.0, color.gamma_multiply(0.45)))
        .corner_radius(10.0)
        .inner_margin(egui::Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).small().color(color));
        });
}

fn endpoint_short_name(list: &[EndpointInfo], id: Option<&str>, fallback: &str) -> String {
    let Some(target) = id else {
        return fallback.to_string();
    };
    list.iter()
        .find(|e| e.id == target)
        .map(|e| shorten_device_name(&e.name))
        .unwrap_or_else(|| fallback.to_string())
}

fn shorten_device_name(name: &str) -> String {
    name.replace(" (SteelSeries Sonar Virtual Audio Device)", " (Sonar)")
        .replace(" (High Definition Audio Device)", "")
        .replace(" (NVIDIA High Definition Audio)", " (HDMI)")
}

fn apply_dark_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG_APP;
    visuals.window_fill = SURFACE_CARD;
    visuals.widgets.noninteractive.bg_fill = SURFACE_CARD;
    visuals.widgets.inactive.bg_fill = SURFACE_ELEVATED;
    visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(42, 48, 64);
    visuals.widgets.active.bg_fill = egui::Color32::from_rgb(54, 62, 82);
    visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, TEXT_PRIMARY);
    visuals.selection.bg_fill = egui::Color32::from_rgb(77, 166, 247).gamma_multiply(0.35);
    ctx.set_visuals(visuals);
}

fn icon_rgba() -> (Vec<u8>, u32, u32) {
    const SIZE: usize = 32;
    let mut rgba = vec![0u8; SIZE * SIZE * 4];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let idx = (y * SIZE + x) * 4;
            let border = x < 2 || x >= SIZE - 2 || y < 2 || y >= SIZE - 2;
            let bar = ((7..=10).contains(&x) && (12..=24).contains(&y))
                || ((14..=17).contains(&x) && (7..=24).contains(&y))
                || ((21..=24).contains(&x) && (10..=24).contains(&y));

            if bar {
                rgba[idx] = 255;
                rgba[idx + 1] = 115;
                rgba[idx + 2] = 36;
                rgba[idx + 3] = 255;
            } else if border {
                rgba[idx] = 68;
                rgba[idx + 1] = 74;
                rgba[idx + 2] = 92;
                rgba[idx + 3] = 255;
            } else {
                rgba[idx] = 24;
                rgba[idx + 1] = 26;
                rgba[idx + 2] = 34;
                rgba[idx + 3] = 255;
            }
        }
    }
    (rgba, SIZE as u32, SIZE as u32)
}

fn build_tray_icon() -> Icon {
    let (rgba, w, h) = icon_rgba();
    Icon::from_rgba(rgba, w, h).expect("valid tray icon RGBA")
}

fn build_window_icon() -> egui::IconData {
    let (rgba, width, height) = icon_rgba();
    egui::IconData {
        rgba,
        width,
        height,
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();

    if args.iter().any(|a| a == "--setup") {
        if let Err(e) = setup::run_setup_cli() {
            eprintln!("Setup failed: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }

    if args.iter().any(|a| a == "--uninstall") {
        if let Err(e) = setup::run_uninstall_cli() {
            eprintln!("Uninstall failed: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }

    if args.iter().any(|a| a == "--hid-probe") {
        hid::probe_devices();
        return Ok(());
    }

    if args.iter().any(|a| a == "--probe") {
        audio::init_com();
        match audio::list_endpoints(true) {
            Ok(list) => {
                for ep in list {
                    println!(
                        "[{:<7}] {:<56} | vol={:>3}% mute={:<5} peak={:.3} | {} {}",
                        ep.flow,
                        ep.name,
                        (ep.volume * 100.0).round() as u32,
                        ep.muted,
                        ep.peak,
                        ep.probe_status,
                        ep.mix_format
                    );
                }
            }
            Err(e) => eprintln!("Probe failed: {e}"),
        }
        return Ok(());
    }

    if let Some(pos) = args.iter().position(|a| a == "--ui") {
        let port: u16 = args
            .get(pos + 1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        if port == 0 {
            return Ok(());
        }
        let options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([956.0, 520.0])
                .with_resizable(false)
                .with_maximize_button(false)
                .with_icon(Arc::new(build_window_icon())),
            ..Default::default()
        };
        return eframe::run_native(
            "Rusty Steel",
            options,
            Box::new(move |_cc| Ok(Box::new(MixerUiApp::new(port)))),
        );
    }

    daemon::run_daemon(build_tray_icon());
    Ok(())
}
