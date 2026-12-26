use crate::ipc::HidDeviceSnapshot;
use hidapi::HidApi;
use std::sync::{
    atomic::{AtomicBool, AtomicU32, Ordering},
    Arc,
};
use std::thread::{self, JoinHandle};
use std::time::Duration;

pub const STEELSERIES_VID: u16 = 0x1038;
pub const ARCTIS_7_PLUS_PID: u16 = 0x220E;

pub fn list_steelseries_devices() -> Vec<HidDeviceSnapshot> {
    let Ok(api) = HidApi::new() else {
        return Vec::new();
    };
    let mut out: Vec<HidDeviceSnapshot> = Vec::new();
    for dev in api.device_list() {
        if dev.vendor_id() != STEELSERIES_VID {
            continue;
        }
        let pid = dev.product_id();
        let prod = dev
            .product_string()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("SteelSeries Device ({pid:04X})"));

        if let Some(existing) = out.iter_mut().find(|d| d.pid == pid) {
            if existing.name.starts_with("SteelSeries Device") && !prod.starts_with("SteelSeries Device") {
                existing.name = prod;
            }
            continue;
        }

        let lower = prod.to_lowercase();
        let kind = if pid == ARCTIS_7_PLUS_PID
            || lower.contains("arctis")
            || lower.contains("nova")
            || lower.contains("headset")
        {
            "headset"
        } else if lower.contains("aerox")
            || lower.contains("rival")
            || lower.contains("prime")
            || lower.contains("sensei")
            || lower.contains("mouse")
        {
            "mouse"
        } else {
            "device"
        };

        out.push(HidDeviceSnapshot {
            vid: STEELSERIES_VID,
            pid,
            name: prod,
            kind: kind.to_string(),
            supports_battery: pid == ARCTIS_7_PLUS_PID,
        });
    }
    out.sort_by_key(|d| (if d.kind == "headset" { 0 } else if d.kind == "mouse" { 1 } else { 2 }, d.pid));
    out
}

pub fn probe_devices() {
    let Ok(api) = HidApi::new() else {
        eprintln!("HidApi::new() failed");
        return;
    };
    for dev in api.device_list() {
        if dev.vendor_id() == STEELSERIES_VID {
            println!(
                "PID=0x{:04X} iface={} usage_page=0x{:04X} usage=0x{:04X} prod={:?} path={:?}",
                dev.product_id(),
                dev.interface_number(),
                dev.usage_page(),
                dev.usage(),
                dev.product_string(),
                dev.path()
            );
            if dev.product_id() == ARCTIS_7_PLUS_PID && dev.usage_page() >= 0xFF00 {
                if let Ok(h) = dev.open_device(&api) {
                    let _ = h.set_blocking_mode(false);
                    let mut pkt = [0u8; 65];
                    pkt[1] = 0xB0; // Arctis 7+ status request
                    let w = h.write(&pkt);
                    thread::sleep(Duration::from_millis(60));
                    let mut buf = [0u8; 64];
                    let r = h.read_timeout(&mut buf, 100);
                    println!("  write={w:?}, read={r:?}, data={:02X?}", &buf[..16]);
                }
            }
        }
    }
}

pub struct HidPoller {
    stop_flag: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    chatmix_bits: Arc<AtomicU32>,
    chatmix_dirty: Arc<AtomicBool>,
    battery_pct: Arc<AtomicU32>, // u32::MAX = unknown/off
    handle: Option<JoinHandle<()>>,
}

impl HidPoller {
    pub fn start() -> Self {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));
        let chatmix_bits = Arc::new(AtomicU32::new(0.0f32.to_bits()));
        let chatmix_dirty = Arc::new(AtomicBool::new(false));
        let battery_pct = Arc::new(AtomicU32::new(u32::MAX));

        let stop = Arc::clone(&stop_flag);
        let pause_flag = Arc::clone(&paused);
        let cm_bits = Arc::clone(&chatmix_bits);
        let cm_dirty = Arc::clone(&chatmix_dirty);
        let bat = Arc::clone(&battery_pct);

        let handle = thread::spawn(move || {
            run_hid_loop(stop, pause_flag, cm_bits, cm_dirty, bat);
        });

        Self {
            stop_flag,
            paused,
            chatmix_bits,
            chatmix_dirty,
            battery_pct,
            handle: Some(handle),
        }
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    pub fn take_chatmix(&self) -> Option<f32> {
        if self.chatmix_dirty.swap(false, Ordering::Relaxed) {
            Some(f32::from_bits(self.chatmix_bits.load(Ordering::Relaxed)))
        } else {
            None
        }
    }

    pub fn battery_percent(&self) -> Option<u32> {
        let v = self.battery_pct.load(Ordering::Relaxed);
        if v == u32::MAX { None } else { Some(v) }
    }
}

impl Drop for HidPoller {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn run_hid_loop(
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    chatmix_bits: Arc<AtomicU32>,
    chatmix_dirty: Arc<AtomicBool>,
    battery_pct: Arc<AtomicU32>,
) {
    let mut last_game: Option<u8> = None;
    let mut last_chat: Option<u8> = None;

    while !stop.load(Ordering::Relaxed) {
        if paused.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(400));
            continue;
        }
        let Ok(api) = HidApi::new() else {
            thread::sleep(Duration::from_secs(2));
            continue;
        };

        // Find Arctis 7+ vendor HID interface (usage_page 0xFFC0 / iface 3)
        let target = api
            .device_list()
            .find(|d| {
                d.vendor_id() == STEELSERIES_VID
                    && d.product_id() == ARCTIS_7_PLUS_PID
                    && d.usage_page() == 0xFFC0
            })
            .and_then(|d| d.open_device(&api).ok());

        let Some(dev) = target else {
            battery_pct.store(u32::MAX, Ordering::Relaxed);
            thread::sleep(Duration::from_secs(2));
            continue;
        };

        let _ = dev.set_blocking_mode(false);
        let mut tick = 0u32;

        while !stop.load(Ordering::Relaxed) {
            if tick % 25 == 0 {
                let mut pkt = [0u8; 65];
                pkt[1] = 0xB0;
                if dev.write(&pkt).is_err() {
                    break;
                }
            }
            tick = tick.wrapping_add(1);

            let mut buf = [0u8; 64];
            match dev.read_timeout(&mut buf, 40) {
                Ok(n) if n >= 6 => {
                    // Status response (0xB0) or ChatMix event (0x45)
                    if buf[0] == 0xB0 {
                        // Battery: byte 2 (0..4 scale or 0..100 depending on firmware; byte 1 = headset connected)
                        if buf[1] == 0x01 || buf[1] == 0x03 {
                            let raw_bat = buf[2];
                            let pct = if raw_bat <= 4 {
                                (raw_bat as u32) * 25
                            } else {
                                (raw_bat as u32).min(100)
                            };
                            battery_pct.store(pct, Ordering::Relaxed);
                        } else if buf[1] == 0x02 {
                            // Headset turned off / disconnected from dongle
                            battery_pct.store(u32::MAX, Ordering::Relaxed);
                        }

                        let g = buf[4].min(100);
                        let c = buf[5].min(100);
                        if last_game != Some(g) || last_chat != Some(c) {
                            last_game = Some(g);
                            last_chat = Some(c);
                            let mix = compute_chatmix(g, c);
                            chatmix_bits.store(mix.to_bits(), Ordering::Relaxed);
                            chatmix_dirty.store(true, Ordering::Relaxed);
                        }
                    } else if buf[0] == 0x45 && n >= 3 {
                        let g = buf[1].min(100);
                        let c = buf[2].min(100);
                        if last_game != Some(g) || last_chat != Some(c) {
                            last_game = Some(g);
                            last_chat = Some(c);
                            let mix = compute_chatmix(g, c);
                            chatmix_bits.store(mix.to_bits(), Ordering::Relaxed);
                            chatmix_dirty.store(true, Ordering::Relaxed);
                        }
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        thread::sleep(Duration::from_millis(500));
    }
}

#[inline]
fn compute_chatmix(game: u8, chat: u8) -> f32 {
    // 100/100 -> 0.0 (center); 100/0 -> -1.0 (full Game); 0/100 -> +1.0 (full Chat)
    let g = game as f32 / 100.0;
    let c = chat as f32 / 100.0;
    (c - g).clamp(-1.0, 1.0)
}
