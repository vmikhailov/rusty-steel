use crate::audio::EndpointInfo;
use crate::setup::SetupStatus;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::time::Duration;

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
