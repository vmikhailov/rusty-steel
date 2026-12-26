use crate::audio::{self, EndpointInfo, SonarPin};
use crate::bridge::{ChannelBridge, RouteConfig};
use crate::config::{self, AppConfig, ChannelConfig};
use crate::eq::EqPreset;
use crate::hid::{self, HidPoller};
use crate::ipc::{ChannelEffects, ChannelSnapshot, DaemonReply, DaemonState, HidDeviceSnapshot, UiCommand};
use crate::setup::SetupStatus;
use crate::single_instance::SingleInstanceGuard;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::thread;
use std::time::Duration;
use tray_icon::{
    menu::{Menu, MenuEvent, MenuItem},
    Icon, TrayIconBuilder, TrayIconEvent,
};
use windows::core::w;
use windows::Win32::System::RemoteDesktop::{
    ProcessIdToSessionId, WTSGetActiveConsoleSessionId,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, FindWindowW, GetSystemMetrics, PeekMessageW, SetForegroundWindow, ShowWindow,
    TranslateMessage, MSG, PM_REMOVE, SM_REMOTESESSION, SW_RESTORE,
};

fn is_inactive_session() -> bool {
    unsafe {
        if GetSystemMetrics(SM_REMOTESESSION) != 0 {
            return true;
        }
        let mut my_session = 0u32;
        if ProcessIdToSessionId(GetCurrentProcessId(), &mut my_session).is_ok() {
            let active_console = WTSGetActiveConsoleSessionId();
            if active_console != 0xFFFF_FFFF && my_session != active_console {
                return true;
            }
        }
        false
    }
}

struct DaemonChannel {
    id: &'static str,
    title: &'static str,
    is_master: bool,
    is_capture: bool,
    enabled: bool,
    source_endpoint_id: Option<String>,
    target_endpoint_id: Option<String>,
    eq_preset: String,
    effects: ChannelEffects,
    volume: f32,
    muted: bool,
    peak: f32,
    bridge: Option<ChannelBridge>,
}

impl DaemonChannel {
    fn route_config(&self) -> RouteConfig {
        RouteConfig {
            source_id: self.source_endpoint_id.clone(),
            target_id: self.target_endpoint_id.clone(),
            is_capture_source: self.is_capture,
            enabled: self.enabled,
        }
    }

    fn snapshot(&self) -> ChannelSnapshot {
        ChannelSnapshot {
            id: self.id.to_string(),
            title: self.title.to_string(),
            is_master: self.is_master,
            is_capture: self.is_capture,
            enabled: self.enabled,
            source_endpoint_id: self.source_endpoint_id.clone(),
            target_endpoint_id: self.target_endpoint_id.clone(),
            eq_preset: self.eq_preset.clone(),
            effects: self.effects.clone(),
            volume: self.volume,
            muted: self.muted,
            peak: self.peak,
            bridge_status: self
                .bridge
                .as_ref()
                .map(|b| b.status())
                .unwrap_or_else(|| "Master Gain".to_string()),
        }
    }
}

struct DaemonCore {
    endpoints: Vec<EndpointInfo>,
    channels: Vec<DaemonChannel>,
    setup_status: SetupStatus,
    chatmix: f32,
    kb_target: String,
    last_os_vol: f32,
    last_os_muted: bool,
    arctis_sidetone: f32,
    aerox_dpi: u32,
    aerox_polling_hz: u32,
    hid_devices: Vec<HidDeviceSnapshot>,
    hid_poller: HidPoller,
    hid_scan_ticks: u32,
    rdp_standby: bool,
}

impl DaemonCore {
    fn new() -> Self {
        audio::init_com();
        audio::enable_sonar_endpoints();

        let endpoints = audio::list_endpoints(true).unwrap_or_default();
        let setup_status = SetupStatus::from_endpoints(&endpoints);

        let find_pin = |pin: SonarPin| -> Option<String> {
            endpoints
                .iter()
                .find(|e| e.sonar_pin == pin)
                .map(|e| e.id.clone())
        };
        let find_ep = |needle: &str, flow: &str| -> Option<String> {
            endpoints
                .iter()
                .find(|e| e.flow == flow && e.name.contains(needle))
                .map(|e| e.id.clone())
        };

        let game_source = find_ep("RSS Game", "Render")
            .or_else(|| find_ep("Hi-Fi Cable Input (VB-Audio", "Render"))
            .or_else(|| find_pin(SonarPin::Game));
        let chat_source = find_ep("RSS Chat", "Render")
            .or_else(|| find_ep("CABLE In 16ch (VB-Audio", "Render"))
            .or_else(|| find_ep("CABLE Input (VB-Audio", "Render"))
            .or_else(|| find_pin(SonarPin::Chat));

        let spdif_id = find_ep("Digital Audio (S/PDIF)", "Render");
        let arctis_id = find_ep("Arctis 7+", "Render");
        for ep_id in [&spdif_id, &arctis_id].into_iter().flatten() {
            audio::set_endpoint_volume(ep_id, 1.0);
            audio::set_endpoint_mute(ep_id, false);
        }

        let saved = config::load_config();
        let has_ep = |id: &str| endpoints.iter().any(|e| e.id == id);
        let kb_target = match saved.kb_target.as_str() {
            "game" | "chat" | "master" => saved.kb_target.clone(),
            _ => "master".to_string(),
        };
        let init_kb_vol = saved
            .channels
            .get(&kb_target)
            .map(|c| c.volume.clamp(0.0, 1.0))
            .unwrap_or(1.0);
        let init_kb_muted = saved
            .channels
            .get(&kb_target)
            .map(|c| c.muted)
            .unwrap_or(false);

        if let Some(ref game_id) = game_source {
            audio::set_endpoint_volume(game_id, init_kb_vol);
            audio::set_endpoint_mute(game_id, init_kb_muted);
            if endpoints
                .iter()
                .any(|e| e.id == *game_id && e.is_virtual && !e.is_sonar)
            {
                audio::set_default_playback_device(game_id);
            }
        }
        if let Some(ref chat_id) = chat_source {
            audio::set_endpoint_volume(chat_id, 1.0);
            audio::set_endpoint_mute(chat_id, false);
        }

        let mut master_ch = DaemonChannel {
            id: "master",
            title: "MASTER",
            is_master: true,
            is_capture: false,
            enabled: true,
            source_endpoint_id: None,
            target_endpoint_id: None,
            eq_preset: "Global".into(),
            effects: ChannelEffects::default(),
            volume: 1.0,
            muted: false,
            peak: 0.0,
            bridge: None,
        };
        if let Some(c) = saved.channels.get("master") {
            master_ch.volume = c.volume.clamp(0.0, 1.0);
            master_ch.muted = c.muted;
        }

        let mut game_ch = DaemonChannel {
            id: "game",
            title: "GAME",
            is_master: false,
            is_capture: false,
            enabled: true,
            source_endpoint_id: game_source,
            target_endpoint_id: spdif_id,
            eq_preset: "Music: Deep".into(),
            effects: ChannelEffects::default(),
            volume: 1.0,
            muted: false,
            peak: 0.0,
            bridge: None,
        };
        if let Some(c) = saved.channels.get("game") {
            game_ch.enabled = c.enabled;
            game_ch.volume = c.volume.clamp(0.0, 1.0);
            game_ch.muted = c.muted;
            game_ch.eq_preset = c.eq_preset.clone();
            game_ch.effects = c.effects.clone();
            if let Some(ref tgt) = c.target_endpoint_id {
                game_ch.target_endpoint_id = Some(tgt.clone());
                if has_ep(tgt) {
                    audio::set_endpoint_volume(tgt, 1.0);
                    audio::set_endpoint_mute(tgt, false);
                }
            }
        }
        let game_bridge = ChannelBridge::new(game_ch.route_config());
        game_bridge.set_preset(EqPreset::from_name(&game_ch.eq_preset));
        game_bridge.set_effects(game_ch.effects.clone());
        game_ch.bridge = Some(game_bridge);

        let mut chat_ch = DaemonChannel {
            id: "chat",
            title: "CHAT",
            is_master: false,
            is_capture: false,
            enabled: true,
            source_endpoint_id: chat_source,
            target_endpoint_id: arctis_id,
            eq_preset: "Clarity".into(),
            effects: ChannelEffects::default(),
            volume: 1.0,
            muted: false,
            peak: 0.0,
            bridge: None,
        };
        if let Some(c) = saved.channels.get("chat") {
            chat_ch.enabled = c.enabled;
            chat_ch.volume = c.volume.clamp(0.0, 1.0);
            chat_ch.muted = c.muted;
            chat_ch.eq_preset = c.eq_preset.clone();
            chat_ch.effects = c.effects.clone();
            if let Some(ref tgt) = c.target_endpoint_id {
                chat_ch.target_endpoint_id = Some(tgt.clone());
                if has_ep(tgt) {
                    audio::set_endpoint_volume(tgt, 1.0);
                    audio::set_endpoint_mute(tgt, false);
                }
            }
        }
        let chat_bridge = ChannelBridge::new(chat_ch.route_config());
        chat_bridge.set_preset(EqPreset::from_name(&chat_ch.eq_preset));
        chat_bridge.set_effects(chat_ch.effects.clone());
        chat_ch.bridge = Some(chat_bridge);

        let mut mic_ch = DaemonChannel {
            id: "mic",
            title: "MIC",
            is_master: false,
            is_capture: true,
            enabled: true,
            source_endpoint_id: find_ep("Microphone (2- Arctis 7+)", "Capture"),
            target_endpoint_id: find_pin(SonarPin::MicRender),
            eq_preset: "Flat".into(),
            effects: ChannelEffects::default(),
            volume: 0.75,
            muted: false,
            peak: 0.0,
            bridge: None,
        };
        if let Some(c) = saved.channels.get("mic") {
            mic_ch.enabled = c.enabled;
            mic_ch.volume = c.volume.clamp(0.0, 1.0);
            mic_ch.muted = c.muted;
            mic_ch.eq_preset = c.eq_preset.clone();
            mic_ch.effects = c.effects.clone();
            if let Some(ref src) = c.source_endpoint_id {
                mic_ch.source_endpoint_id = Some(src.clone());
            }
        }
        let mic_bridge = ChannelBridge::new(mic_ch.route_config());
        mic_bridge.set_preset(EqPreset::from_name(&mic_ch.eq_preset));
        mic_bridge.set_effects(mic_ch.effects.clone());
        mic_ch.bridge = Some(mic_bridge);

        let inactive = is_inactive_session();
        let mut core = Self {
            endpoints,
            channels: vec![master_ch, game_ch, chat_ch, mic_ch],
            setup_status,
            chatmix: saved.chatmix.clamp(-1.0, 1.0),
            kb_target,
            last_os_vol: init_kb_vol,
            last_os_muted: init_kb_muted,
            arctis_sidetone: 0.35,
            aerox_dpi: 1600,
            aerox_polling_hz: 1000,
            hid_devices: hid::list_steelseries_devices(),
            hid_poller: HidPoller::start(),
            hid_scan_ticks: 0,
            rdp_standby: inactive,
        };
        if inactive {
            core.apply_session_standby(true);
        } else {
            core.update_gains();
            core.sync_telemetry();
        }
        core
    }

    fn apply_session_standby(&mut self, standby: bool) {
        self.rdp_standby = standby;
        self.hid_poller.set_paused(standby);
        if standby {
            for ch in &mut self.channels {
                ch.peak = 0.0;
                if let Some(bridge) = &ch.bridge {
                    let mut cfg = ch.route_config();
                    cfg.enabled = false;
                    bridge.update_route(cfg);
                }
            }
            return;
        }

        if let Ok(list) = audio::list_endpoints(true) {
            self.setup_status = SetupStatus::from_endpoints(&list);
            self.endpoints = list;
        }
        self.hid_devices = hid::list_steelseries_devices();
        for ch in &self.channels {
            if !ch.is_master && !ch.is_capture {
                if let Some(ref src) = ch.source_endpoint_id {
                    audio::set_endpoint_volume(src, 1.0);
                    audio::set_endpoint_mute(src, false);
                }
                if let Some(ref tgt) = ch.target_endpoint_id {
                    audio::set_endpoint_volume(tgt, 1.0);
                    audio::set_endpoint_mute(tgt, false);
                }
            }
            if let Some(bridge) = &ch.bridge {
                bridge.set_preset(EqPreset::from_name(&ch.eq_preset));
                bridge.set_effects(ch.effects.clone());
                bridge.update_route(ch.route_config());
            }
        }
        self.update_gains();
        self.sync_telemetry();
    }

    fn update_gains(&self) {
        let master_gain = if self.channels[0].muted {
            0.0
        } else {
            self.channels[0].volume
        };
        let game_mix = (1.0 - self.chatmix.max(0.0)).clamp(0.0, 1.0);
        let chat_mix = (1.0 + self.chatmix.min(0.0)).clamp(0.0, 1.0);

        for ch in &self.channels {
            let Some(bridge) = &ch.bridge else {
                continue;
            };
            let g = if ch.muted || !ch.enabled {
                0.0
            } else if ch.id == "game" {
                ch.volume * master_gain * game_mix
            } else if ch.id == "chat" {
                ch.volume * master_gain * chat_mix
            } else {
                ch.volume
            };
            bridge.set_gain(g);
        }
    }

    fn save_state(&self) {
        let mut cfg = AppConfig {
            chatmix: self.chatmix,
            kb_target: self.kb_target.clone(),
            channels: Default::default(),
        };
        for ch in &self.channels {
            cfg.channels.insert(
                ch.id.to_string(),
                ChannelConfig {
                    enabled: ch.enabled,
                    volume: ch.volume,
                    muted: ch.muted,
                    eq_preset: ch.eq_preset.clone(),
                    effects: ch.effects.clone(),
                    target_endpoint_id: ch.target_endpoint_id.clone(),
                    source_endpoint_id: ch.source_endpoint_id.clone(),
                },
            );
        }
        config::save_config(&cfg);
    }

    fn sync_telemetry(&mut self) {
        for ch in &mut self.channels {
            if let Some(src_id) = ch.source_endpoint_id.as_deref() {
                if let Some(ep) = self.endpoints.iter().find(|e| e.id == src_id) {
                    ch.peak = ep.peak;
                }
            }
        }
        let max_peak = self
            .channels
            .iter()
            .filter(|c| !c.is_master && !c.is_capture && c.enabled)
            .map(|c| c.peak)
            .fold(0.0f32, f32::max);
        if let Some(master) = self.channels.iter_mut().find(|c| c.is_master) {
            master.peak = max_peak;
        }
    }

    fn tick(&mut self) -> bool {
        let inactive = is_inactive_session();
        if inactive != self.rdp_standby {
            self.apply_session_standby(inactive);
        }
        if self.rdp_standby {
            return true;
        }

        if let Ok(fresh) = audio::list_endpoints(false) {
            for item in fresh {
                if let Some(existing) = self
                    .endpoints
                    .iter_mut()
                    .find(|e| e.id == item.id && e.flow == item.flow)
                {
                    existing.volume = item.volume;
                    existing.muted = item.muted;
                    existing.peak = item.peak;
                } else {
                    self.endpoints.push(item);
                }
            }
            self.sync_telemetry();
        }

        self.hid_scan_ticks = self.hid_scan_ticks.wrapping_add(1);
        if self.hid_scan_ticks % 25 == 0 {
            self.hid_devices = hid::list_steelseries_devices();
        }

        if let Some(mix) = self.hid_poller.take_chatmix() {
            if (mix - self.chatmix).abs() > 0.005 {
                self.chatmix = mix;
                self.update_gains();
                self.save_state();
            }
        }

        if let Some(game_src_id) = self
            .channels
            .get(1)
            .and_then(|c| c.source_endpoint_id.as_deref())
        {
            if let Some(ep) = self.endpoints.iter().find(|e| e.id == game_src_id) {
                if (ep.volume - self.last_os_vol).abs() > 0.005 || ep.muted != self.last_os_muted {
                    self.last_os_vol = ep.volume;
                    self.last_os_muted = ep.muted;
                    if let Some(target_ch) =
                        self.channels.iter_mut().find(|c| c.id == self.kb_target)
                    {
                        target_ch.volume = ep.volume;
                        target_ch.muted = ep.muted;
                    }
                    self.update_gains();
                    self.save_state();
                }
            }
        }
        false
    }

    fn state(&self) -> DaemonState {
        let channels = self
            .channels
            .iter()
            .map(|c| {
                let mut snap = c.snapshot();
                if self.rdp_standby && !snap.is_master {
                    snap.bridge_status = "Standby (Inactive Session)".to_string();
                }
                snap
            })
            .collect();
        DaemonState {
            channels,
            endpoints: self.endpoints.clone(),
            hid_devices: self.hid_devices.clone(),
            setup_status: self.setup_status.clone(),
            chatmix: self.chatmix,
            kb_target: self.kb_target.clone(),
            battery_pct: self.hid_poller.battery_percent(),
            arctis_sidetone: self.arctis_sidetone,
            aerox_dpi: self.aerox_dpi,
            aerox_polling_hz: self.aerox_polling_hz,
        }
    }

    fn handle_cmd(&mut self, cmd: UiCommand) -> DaemonReply {
        match cmd {
            UiCommand::GetState => return DaemonReply::State(self.state()),
            UiCommand::SetVolume { id, volume } => {
                if let Some(ch) = self.channels.iter_mut().find(|c| c.id == id) {
                    ch.volume = volume.clamp(0.0, 1.0);
                }
                if id == self.kb_target {
                    self.last_os_vol = volume;
                    if let Some(gid) = self
                        .channels
                        .get(1)
                        .and_then(|c| c.source_endpoint_id.as_deref())
                    {
                        audio::set_endpoint_volume(gid, volume);
                    }
                }
                self.update_gains();
                self.save_state();
            }
            UiCommand::SetMute { id, muted } => {
                if let Some(ch) = self.channels.iter_mut().find(|c| c.id == id) {
                    ch.muted = muted;
                }
                if id == self.kb_target {
                    self.last_os_muted = muted;
                    if let Some(gid) = self
                        .channels
                        .get(1)
                        .and_then(|c| c.source_endpoint_id.as_deref())
                    {
                        audio::set_endpoint_mute(gid, muted);
                    }
                }
                self.update_gains();
                self.save_state();
            }
            UiCommand::SetEnabled { id, enabled } => {
                if let Some(ch) = self.channels.iter_mut().find(|c| c.id == id) {
                    ch.enabled = enabled;
                    if let Some(b) = &ch.bridge {
                        b.update_route(ch.route_config());
                    }
                }
                self.update_gains();
                self.save_state();
            }
            UiCommand::SetPreset { id, preset } => {
                if let Some(ch) = self.channels.iter_mut().find(|c| c.id == id) {
                    ch.eq_preset = preset.clone();
                    if let Some(b) = &ch.bridge {
                        b.set_preset(EqPreset::from_name(&preset));
                    }
                }
                self.save_state();
            }
            UiCommand::SetEffects { id, effects } => {
                if let Some(ch) = self.channels.iter_mut().find(|c| c.id == id) {
                    ch.effects = effects.clone();
                    if let Some(b) = &ch.bridge {
                        b.set_effects(effects);
                    }
                }
                self.save_state();
            }
            UiCommand::SetRoute {
                id,
                source_id,
                target_id,
            } => {
                if let Some(ref tgt) = target_id {
                    audio::set_endpoint_volume(tgt, 1.0);
                    audio::set_endpoint_mute(tgt, false);
                }
                if let Some(ch) = self.channels.iter_mut().find(|c| c.id == id) {
                    if let Some(s) = source_id {
                        ch.source_endpoint_id = Some(s);
                    }
                    if let Some(t) = target_id {
                        ch.target_endpoint_id = Some(t);
                    }
                    if let Some(b) = &ch.bridge {
                        b.update_route(ch.route_config());
                    }
                }
                self.save_state();
            }
            UiCommand::SetChatMix { chatmix } => {
                self.chatmix = chatmix.clamp(-1.0, 1.0);
                self.update_gains();
                self.save_state();
            }
            UiCommand::SetKbTarget { target } => {
                self.kb_target = target;
                if let Some(ch) = self.channels.iter().find(|c| c.id == self.kb_target) {
                    self.last_os_vol = ch.volume;
                    self.last_os_muted = ch.muted;
                    if let Some(gid) = self
                        .channels
                        .get(1)
                        .and_then(|c| c.source_endpoint_id.as_deref())
                    {
                        audio::set_endpoint_volume(gid, ch.volume);
                        audio::set_endpoint_mute(gid, ch.muted);
                    }
                }
                self.save_state();
            }
            UiCommand::SetDevicePref {
                sidetone,
                dpi,
                polling_hz,
            } => {
                self.arctis_sidetone = sidetone;
                self.aerox_dpi = dpi;
                self.aerox_polling_hz = polling_hz;
            }
            UiCommand::RefreshAfterSetup => {
                audio::enable_sonar_endpoints();
                if let Ok(list) = audio::list_endpoints(true) {
                    self.setup_status = SetupStatus::from_endpoints(&list);
                    self.endpoints = list;
                    let find_ep = |needle: &str, flow: &str| -> Option<String> {
                        self.endpoints
                            .iter()
                            .find(|e| e.flow == flow && e.name.contains(needle))
                            .map(|e| e.id.clone())
                    };
                    let game_src = find_ep("RSS Game", "Render")
                        .or_else(|| find_ep("Hi-Fi Cable Input (VB-Audio", "Render"));
                    let chat_src = find_ep("RSS Chat", "Render")
                        .or_else(|| find_ep("CABLE In 16ch (VB-Audio", "Render"))
                        .or_else(|| find_ep("CABLE Input (VB-Audio", "Render"));
                    for ch in &mut self.channels {
                        if ch.id == "game" {
                            ch.source_endpoint_id = game_src.clone();
                            if let Some(b) = &ch.bridge {
                                b.update_route(ch.route_config());
                            }
                        } else if ch.id == "chat" {
                            ch.source_endpoint_id = chat_src.clone();
                            if let Some(b) = &ch.bridge {
                                b.update_route(ch.route_config());
                            }
                        }
                    }
                    self.sync_telemetry();
                }
            }
        }
        DaemonReply::Ack
    }
}

pub fn run_daemon(tray_icon: Icon) {
    let Some(guard) = SingleInstanceGuard::acquire() else {
        return;
    };

    let should_quit = Arc::new(AtomicBool::new(false));
    let show_ui = Arc::new(AtomicBool::new(false));
    guard.spawn_show_listener(Arc::clone(&show_ui));

    let menu = Menu::new();
    let show_item = MenuItem::new("Show Mixer", true, None);
    let quit_item = MenuItem::new("Exit", true, None);
    let show_id = show_item.id().clone();
    let quit_id = quit_item.id().clone();
    let _ = menu.append(&show_item);
    let _ = menu.append(&quit_item);

    let quit_flag = Arc::clone(&should_quit);
    let show_flag_menu = Arc::clone(&show_ui);
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        if event.id == quit_id {
            quit_flag.store(true, Ordering::Relaxed);
        } else if event.id == show_id {
            show_flag_menu.store(true, Ordering::Relaxed);
        }
    })));

    let show_flag_tray = Arc::clone(&show_ui);
    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
        if matches!(
            event,
            TrayIconEvent::Click {
                button: tray_icon::MouseButton::Left,
                button_state: tray_icon::MouseButtonState::Up,
                ..
            } | TrayIconEvent::DoubleClick {
                button: tray_icon::MouseButton::Left,
                ..
            }
        ) {
            show_flag_tray.store(true, Ordering::Relaxed);
        }
    }));

    let _tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("Rusty Steel")
        .with_icon(tray_icon)
        .build()
        .expect("failed to create tray icon");

    let core = Arc::new(Mutex::new(DaemonCore::new()));
    if let Ok(g) = core.lock() {
        if !g.setup_status.is_ready() {
            show_ui.store(true, Ordering::Relaxed);
        }
    }

    // Start localhost IPC server
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind IPC port");
    let ipc_port = listener.local_addr().expect("local_addr").port();
    let core_ipc = Arc::clone(&core);
    let quit_ipc = Arc::clone(&should_quit);
    thread::spawn(move || {
        let _ = listener.set_nonblocking(true);
        while !quit_ipc.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let c = Arc::clone(&core_ipc);
                    thread::spawn(move || handle_client(stream, c));
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(15));
                }
                Err(_) => break,
            }
        }
    });

    // Background telemetry/keyboard/ChatMix tick loop (80 ms)
    let core_tick = Arc::clone(&core);
    let quit_tick = Arc::clone(&should_quit);
    thread::spawn(move || {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_MULTITHREADED,
            );
        }
        while !quit_tick.load(Ordering::Relaxed) {
            let standby = if let Ok(mut g) = core_tick.lock() {
                g.tick()
            } else {
                false
            };
            thread::sleep(Duration::from_millis(if standby { 500 } else { 80 }));
        }
    });

    // Always start minimized in tray (no GPU/UI process until user clicks tray icon)
    let mut ui_child: Option<Child> = None;

    // Win32 message loop for TrayIcon
    let mut msg = MSG::default();
    while !should_quit.load(Ordering::Relaxed) {
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        // Reap exited UI child
        if let Some(ref mut child) = ui_child {
            if let Ok(Some(_)) = child.try_wait() {
                ui_child = None;
            }
        }

        if show_ui.swap(false, Ordering::Relaxed) {
            if ui_child.is_none() {
                ui_child = spawn_ui_process(ipc_port);
            } else {
                unsafe {
                    if let Ok(hwnd) = FindWindowW(None, w!("Rusty Steel")) {
                        if !hwnd.0.is_null() {
                            let _ = ShowWindow(hwnd, SW_RESTORE);
                            let _ = SetForegroundWindow(hwnd);
                        }
                    }
                }
            }
        }

        thread::sleep(Duration::from_millis(30));
    }

    if let Some(mut child) = ui_child.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
    if let Ok(g) = core.lock() {
        g.save_state();
    }
    drop(guard);
}

fn spawn_ui_process(port: u16) -> Option<Child> {
    let exe = std::env::current_exe().ok()?;
    Command::new(exe)
        .args(["--ui", &port.to_string()])
        .spawn()
        .ok()
}

fn handle_client(mut stream: TcpStream, core: Arc<Mutex<DaemonCore>>) {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let Ok(cloned) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(cloned);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() || line.is_empty() {
        return;
    }
    let Ok(cmd) = serde_json::from_str::<UiCommand>(&line) else {
        return;
    };
    let reply = if let Ok(mut g) = core.lock() {
        g.handle_cmd(cmd)
    } else {
        DaemonReply::Ack
    };
    if let Ok(mut out) = serde_json::to_string(&reply) {
        out.push('\n');
        let _ = stream.write_all(out.as_bytes());
    }
}
