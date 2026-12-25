use crate::dsp::EffectsChain;
use crate::eq::{EqChain, EqPreset};
use crate::ipc::ChannelEffects;
use std::collections::VecDeque;
use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering},
    Arc, Mutex,
};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Media::Audio::{
    IAudioCaptureClient, IAudioClient, IAudioRenderClient, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
    WAVEFORMATEX,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};

#[derive(Clone, PartialEq, Eq)]
pub struct RouteConfig {
    pub source_id: Option<String>,
    pub target_id: Option<String>,
    pub is_capture_source: bool,
    pub enabled: bool,
}

pub struct ChannelBridge {
    config: Arc<Mutex<RouteConfig>>,
    gain_bits: Arc<AtomicU32>,
    preset_id: Arc<AtomicU8>,
    effects: Arc<Mutex<ChannelEffects>>,
    effects_gen: Arc<AtomicU64>,
    stop_flag: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    status: Arc<Mutex<String>>,
}

impl ChannelBridge {
    pub fn new(initial: RouteConfig) -> Self {
        let config = Arc::new(Mutex::new(initial));
        let gain_bits = Arc::new(AtomicU32::new(1.0f32.to_bits()));
        let preset_id = Arc::new(AtomicU8::new(EqPreset::Flat as u8));
        let effects = Arc::new(Mutex::new(ChannelEffects::default()));
        let effects_gen = Arc::new(AtomicU64::new(0));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let status = Arc::new(Mutex::new("Idle".to_string()));

        let cfg_clone = Arc::clone(&config);
        let gain_clone = Arc::clone(&gain_bits);
        let preset_clone = Arc::clone(&preset_id);
        let fx_clone = Arc::clone(&effects);
        let fx_gen_clone = Arc::clone(&effects_gen);
        let stop_clone = Arc::clone(&stop_flag);
        let status_clone = Arc::clone(&status);

        let handle = thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            run_bridge_loop(
                cfg_clone,
                gain_clone,
                preset_clone,
                fx_clone,
                fx_gen_clone,
                stop_clone,
                status_clone,
            );
            unsafe {
                CoUninitialize();
            }
        });

        Self {
            config,
            gain_bits,
            preset_id,
            effects,
            effects_gen,
            stop_flag,
            handle: Some(handle),
            status,
        }
    }

    pub fn update_route(&self, next: RouteConfig) {
        if let Ok(mut guard) = self.config.lock() {
            *guard = next;
        }
    }

    pub fn set_gain(&self, gain: f32) {
        self.gain_bits
            .store(gain.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
    }

    pub fn set_preset(&self, preset: EqPreset) {
        self.preset_id.store(preset as u8, Ordering::Relaxed);
    }

    pub fn set_effects(&self, next: ChannelEffects) {
        if let Ok(mut guard) = self.effects.lock() {
            *guard = next;
            self.effects_gen.fetch_add(1, Ordering::Release);
        }
    }

    pub fn status(&self) -> String {
        self.status
            .lock()
            .map(|s| s.clone())
            .unwrap_or_else(|_| "Unknown".into())
    }
}

impl Drop for ChannelBridge {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn set_status(status: &Arc<Mutex<String>>, msg: impl Into<String>) {
    if let Ok(mut g) = status.lock() {
        *g = msg.into();
    }
}

fn run_bridge_loop(
    config: Arc<Mutex<RouteConfig>>,
    gain_bits: Arc<AtomicU32>,
    preset_id: Arc<AtomicU8>,
    effects: Arc<Mutex<ChannelEffects>>,
    effects_gen: Arc<AtomicU64>,
    stop_flag: Arc<AtomicBool>,
    status: Arc<Mutex<String>>,
) {
    while !stop_flag.load(Ordering::Relaxed) {
        let cfg = config.lock().map(|g| g.clone()).unwrap_or(RouteConfig {
            source_id: None,
            target_id: None,
            is_capture_source: false,
            enabled: false,
        });

        if !cfg.enabled {
            set_status(&status, "Bypassed");
            thread::sleep(Duration::from_millis(100));
            continue;
        }

        let (Some(src_id), Some(tgt_id)) = (cfg.source_id.as_deref(), cfg.target_id.as_deref())
        else {
            set_status(&status, "Unrouted");
            thread::sleep(Duration::from_millis(100));
            continue;
        };

        if src_id == tgt_id {
            set_status(&status, "Same device");
            thread::sleep(Duration::from_millis(150));
            continue;
        }

        match unsafe {
            pump_stream(
                src_id,
                tgt_id,
                &cfg,
                &config,
                &gain_bits,
                &preset_id,
                &effects,
                &effects_gen,
                &stop_flag,
                &status,
            )
        } {
            Ok(()) => {}
            Err(e) => {
                set_status(&status, format!("Err: {e}"));
                thread::sleep(Duration::from_millis(400));
            }
        }
    }
}

unsafe fn pump_stream(
    src_id: &str,
    tgt_id: &str,
    active_cfg: &RouteConfig,
    config: &Arc<Mutex<RouteConfig>>,
    gain_bits: &Arc<AtomicU32>,
    preset_id: &Arc<AtomicU8>,
    effects: &Arc<Mutex<ChannelEffects>>,
    effects_gen: &Arc<AtomicU64>,
    stop_flag: &Arc<AtomicBool>,
    status: &Arc<Mutex<String>>,
) -> Result<(), String> {
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
            .map_err(|e| format!("Enumerator: {e}"))?;

    let src_wide: Vec<u16> = src_id.encode_utf16().chain(std::iter::once(0)).collect();
    let tgt_wide: Vec<u16> = tgt_id.encode_utf16().chain(std::iter::once(0)).collect();

    let src_dev = unsafe { enumerator.GetDevice(PCWSTR(src_wide.as_ptr())) }
        .map_err(|e| format!("GetDevice(src): {e}"))?;
    let tgt_dev = unsafe { enumerator.GetDevice(PCWSTR(tgt_wide.as_ptr())) }
        .map_err(|e| format!("GetDevice(tgt): {e}"))?;

    let src_client: IAudioClient = unsafe { src_dev.Activate(CLSCTX_ALL, None) }
        .map_err(|e| format!("Activate(src): {e}"))?;
    let tgt_client: IAudioClient = unsafe { tgt_dev.Activate(CLSCTX_ALL, None) }
        .map_err(|e| format!("Activate(tgt): {e}"))?;

    let src_fmt_ptr: *mut WAVEFORMATEX =
        unsafe { src_client.GetMixFormat() }.map_err(|e| format!("SrcMixFmt: {e}"))?;
    let tgt_fmt_ptr: *mut WAVEFORMATEX =
        unsafe { tgt_client.GetMixFormat() }.map_err(|e| format!("TgtMixFmt: {e}"))?;

    let (in_ch, in_hz, in_bits) = unsafe {
        let f = &*src_fmt_ptr;
        (f.nChannels as usize, f.nSamplesPerSec, f.wBitsPerSample)
    };
    let (out_ch, out_hz, out_bits) = unsafe {
        let f = &*tgt_fmt_ptr;
        (f.nChannels as usize, f.nSamplesPerSec, f.wBitsPerSample)
    };

    let src_flags = if active_cfg.is_capture_source {
        0
    } else {
        AUDCLNT_STREAMFLAGS_LOOPBACK
    };

    // 50 ms shared buffer for resilience under high CPU load
    let buf_100ns = 500_000i64;
    let init_src = unsafe {
        src_client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            src_flags,
            buf_100ns,
            0,
            src_fmt_ptr,
            None,
        )
    };
    let init_tgt = unsafe {
        tgt_client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            0,
            buf_100ns,
            0,
            tgt_fmt_ptr,
            None,
        )
    };

    unsafe {
        CoTaskMemFree(Some(src_fmt_ptr as *const _));
        CoTaskMemFree(Some(tgt_fmt_ptr as *const _));
    }

    init_src.map_err(|e| format!("Init(src): {e}"))?;
    init_tgt.map_err(|e| format!("Init(tgt): {e}"))?;

    let cap: IAudioCaptureClient =
        unsafe { src_client.GetService() }.map_err(|e| format!("GetCapture: {e}"))?;
    let ren: IAudioRenderClient =
        unsafe { tgt_client.GetService() }.map_err(|e| format!("GetRender: {e}"))?;
    let tgt_buf_frames =
        unsafe { tgt_client.GetBufferSize() }.map_err(|e| format!("GetBufSize: {e}"))?;

    unsafe { src_client.Start() }.map_err(|e| format!("Start(src): {e}"))?;
    unsafe { tgt_client.Start() }.map_err(|e| format!("Start(tgt): {e}"))?;
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };

    set_status(
        status,
        format!("Live {in_ch}ch@{in_hz} → {out_ch}ch@{out_hz}"),
    );

    let mut ring: VecDeque<f32> = VecDeque::with_capacity((out_hz as usize) * out_ch / 4);
    let mut resample_pos = 0.0f64;
    let ratio = in_hz as f64 / out_hz as f64;
    let mut scratch_stereo: Vec<[f32; 2]> = Vec::with_capacity(2048);
    let mut eq = EqChain::new(EqPreset::from_u8(preset_id.load(Ordering::Relaxed)), out_hz);
    let mut fx = EffectsChain::new(out_hz);
    let mut seen_fx_gen = u64::MAX;

    while !stop_flag.load(Ordering::Relaxed) {
        if let Ok(cur) = config.try_lock() {
            if *cur != *active_cfg {
                break;
            }
        }

        let gain = f32::from_bits(gain_bits.load(Ordering::Relaxed));
        eq.set_preset(EqPreset::from_u8(preset_id.load(Ordering::Relaxed)));
        let cur_fx_gen = effects_gen.load(Ordering::Acquire);
        if cur_fx_gen != seen_fx_gen {
            if let Ok(g) = effects.try_lock() {
                fx.update_config(g.clone());
                seen_fx_gen = cur_fx_gen;
            }
        }

        // 1. Drain all available captured packets
        loop {
            let pkt_frames = match unsafe { cap.GetNextPacketSize() } {
                Ok(n) => n,
                Err(e) => return Err(format!("GetNextPacketSize: {e}")),
            };
            if pkt_frames == 0 {
                break;
            }

            let mut data_ptr: *mut u8 = std::ptr::null_mut();
            let mut frames_read = 0u32;
            let mut flags = 0u32;

            if unsafe {
                cap.GetBuffer(
                    &mut data_ptr,
                    &mut frames_read,
                    &mut flags,
                    None,
                    None,
                )
            }
            .is_err()
            {
                break;
            }

            let n = frames_read as usize;
            let is_silent = (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0;

            scratch_stereo.clear();
            if is_silent || data_ptr.is_null() {
                scratch_stereo.resize(n, [0.0, 0.0]);
            } else if in_bits == 32 {
                let floats = unsafe {
                    std::slice::from_raw_parts(data_ptr as *const f32, n * in_ch)
                };
                for frame in floats.chunks_exact(in_ch) {
                    scratch_stereo.push(downmix_to_stereo(frame));
                }
            } else if in_bits == 16 {
                let samples = unsafe {
                    std::slice::from_raw_parts(data_ptr as *const i16, n * in_ch)
                };
                for frame in samples.chunks_exact(in_ch) {
                    let l = frame.first().copied().unwrap_or(0) as f32 / 32768.0;
                    let r = frame.get(1).copied().unwrap_or(frame[0]) as f32 / 32768.0;
                    scratch_stereo.push([l, r]);
                }
            } else {
                scratch_stereo.resize(n, [0.0, 0.0]);
            }

            let _ = unsafe { cap.ReleaseBuffer(frames_read) };

            if !scratch_stereo.is_empty() {
                if in_hz == out_hz {
                    for [l, r] in &scratch_stereo {
                        let (el, er) = eq.process(*l * gain, *r * gain);
                        let (fl, fr) = fx.process(el, er);
                        push_out_frame(&mut ring, fl, fr, out_ch);
                    }
                } else {
                    while (resample_pos as usize) < scratch_stereo.len() {
                        let i0 = resample_pos as usize;
                        let i1 = (i0 + 1).min(scratch_stereo.len() - 1);
                        let frac = (resample_pos - i0 as f64) as f32;
                        let s0 = scratch_stereo[i0];
                        let s1 = scratch_stereo[i1];
                        let l = (s0[0] + (s1[0] - s0[0]) * frac) * gain;
                        let r = (s0[1] + (s1[1] - s0[1]) * frac) * gain;
                        let (el, er) = eq.process(l, r);
                        let (fl, fr) = fx.process(el, er);
                        push_out_frame(&mut ring, fl, fr, out_ch);
                        resample_pos += ratio;
                    }
                    resample_pos -= scratch_stereo.len() as f64;
                }
            }
        }

        // Prevent unbounded latency buildup (>100 ms)
        let max_samples = ((out_hz as usize) * out_ch * 100) / 1000;
        if ring.len() > max_samples {
            let drop_count = ring.len() - max_samples / 2;
            ring.drain(..drop_count);
        }

        // 2. Write to render endpoint
        let padding = match unsafe { tgt_client.GetCurrentPadding() } {
            Ok(p) => p,
            Err(e) => return Err(format!("GetCurrentPadding: {e}")),
        };
        let avail_frames = tgt_buf_frames.saturating_sub(padding) as usize;
        let ready_frames = ring.len() / out_ch;
        let to_write = avail_frames.min(ready_frames);

        if to_write > 0 {
            if let Ok(out_ptr) = unsafe { ren.GetBuffer(to_write as u32) }
                && !out_ptr.is_null()
            {
                if out_bits == 32 {
                    let out_slice = unsafe {
                        std::slice::from_raw_parts_mut(out_ptr as *mut f32, to_write * out_ch)
                    };
                    for sample in out_slice.iter_mut() {
                        *sample = ring.pop_front().unwrap_or(0.0).clamp(-1.0, 1.0);
                    }
                } else if out_bits == 16 {
                    let out_slice = unsafe {
                        std::slice::from_raw_parts_mut(out_ptr as *mut i16, to_write * out_ch)
                    };
                    for sample in out_slice.iter_mut() {
                        let v = ring.pop_front().unwrap_or(0.0).clamp(-1.0, 1.0);
                        *sample = (v * 32767.0) as i16;
                    }
                }
                let _ = unsafe { ren.ReleaseBuffer(to_write as u32, 0) };
            }
        }

        thread::sleep(Duration::from_millis(2));
    }

    let _ = unsafe { src_client.Stop() };
    let _ = unsafe { tgt_client.Stop() };
    Ok(())
}

#[inline]
fn downmix_to_stereo(frame: &[f32]) -> [f32; 2] {
    match frame.len() {
        0 => [0.0, 0.0],
        1 => [frame[0], frame[0]],
        2 => [frame[0], frame[1]],
        _ => {
            // Standard 5.1/7.1 layout: FL, FR, FC, LFE, BL, BR, SL, SR
            let fl = frame[0];
            let fr = frame[1];
            let fc = frame.get(2).copied().unwrap_or(0.0) * 0.707;
            let bl = frame.get(4).copied().unwrap_or(0.0) * 0.7;
            let br = frame.get(5).copied().unwrap_or(0.0) * 0.7;
            let sl = frame.get(6).copied().unwrap_or(0.0) * 0.7;
            let sr = frame.get(7).copied().unwrap_or(0.0) * 0.7;
            [(fl + fc + bl + sl).clamp(-1.0, 1.0), (fr + fc + br + sr).clamp(-1.0, 1.0)]
        }
    }
}

#[inline]
fn push_out_frame(ring: &mut VecDeque<f32>, l: f32, r: f32, out_ch: usize) {
    match out_ch {
        1 => ring.push_back((l + r) * 0.5),
        2 => {
            ring.push_back(l);
            ring.push_back(r);
        }
        _ => {
            ring.push_back(l);
            ring.push_back(r);
            for _ in 2..out_ch {
                ring.push_back(0.0);
            }
        }
    }
}
