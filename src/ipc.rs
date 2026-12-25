use crate::audio::EndpointInfo;
use crate::setup::SetupStatus;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChannelEffects {
    pub compressor: bool,
    pub limiter: bool,
    pub noise_gate: bool,
    pub low_cut: bool,
    pub bass_boost: f32,
    pub stereo_width: f32,
    pub crossfeed: bool,
    pub reverb: f32,
    pub echo: f32,
    pub robot: f32,
    pub radio: bool,
    pub pitch: f32,
}

impl Default for ChannelEffects {
    fn default() -> Self {
        Self {
            compressor: false,
            limiter: false,
            noise_gate: false,
            low_cut: false,
            bass_boost: 0.0,
            stereo_width: 1.0,
            crossfeed: false,
            reverb: 0.0,
            echo: 0.0,
            robot: 0.0,
            radio: false,
            pitch: 0.0,
        }
    }
}

impl ChannelEffects {
    pub fn any_active(&self) -> bool {
        self.compressor
            || self.limiter
            || self.noise_gate
            || self.low_cut
            || self.bass_boost > 0.01
            || (self.stereo_width - 1.0).abs() > 0.01
            || self.crossfeed
            || self.reverb > 0.01
            || self.echo > 0.01
            || self.robot > 0.01
            || self.radio
            || self.pitch.abs() > 0.02
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChannelSnapshot {
    pub id: String,
    pub title: String,
    pub is_master: bool,
    pub is_capture: bool,
    pub enabled: bool,
    pub source_endpoint_id: Option<String>,
    pub target_endpoint_id: Option<String>,
    pub eq_preset: String,
    #[serde(default)]
    pub effects: ChannelEffects,
    pub volume: f32,
    pub muted: bool,
    pub peak: f32,
    pub bridge_status: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HidDeviceSnapshot {
    pub vid: u16,
    pub pid: u16,
    pub name: String,
    pub kind: String,
    pub supports_battery: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DaemonState {
    pub channels: Vec<ChannelSnapshot>,
    pub endpoints: Vec<EndpointInfo>,
    pub hid_devices: Vec<HidDeviceSnapshot>,
    pub setup_status: SetupStatus,
    pub chatmix: f32,
    pub kb_target: String,
    pub battery_pct: Option<u32>,
    pub arctis_sidetone: f32,
    pub aerox_dpi: u32,
    pub aerox_polling_hz: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum UiCommand {
    GetState,
    SetVolume { id: String, volume: f32 },
    SetMute { id: String, muted: bool },
    SetEnabled { id: String, enabled: bool },
    SetPreset { id: String, preset: String },
    SetEffects { id: String, effects: ChannelEffects },
    SetRoute { id: String, source_id: Option<String>, target_id: Option<String> },
    SetChatMix { chatmix: f32 },
    SetKbTarget { target: String },
    SetDevicePref { sidetone: f32, dpi: u32, polling_hz: u32 },
    RefreshAfterSetup,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum DaemonReply {
    State(DaemonState),
    Ack,
}

pub fn send_request(port: u16, cmd: &UiCommand) -> Result<DaemonReply, String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .map_err(|e| format!("IPC connect: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));

    let mut payload = serde_json::to_string(cmd).map_err(|e| format!("IPC ser: {e}"))?;
    payload.push('\n');
    stream
        .write_all(payload.as_bytes())
        .map_err(|e| format!("IPC write: {e}"))?;

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .map_err(|e| format!("IPC read: {e}"))?;
    serde_json::from_str(&line).map_err(|e| format!("IPC de: {e}"))
}
