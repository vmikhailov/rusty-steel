use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use windows::core::{Interface, GUID, HRESULT, PCWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
use windows::Win32::Media::Audio::{
    eAll, eCapture, eRender, EDataFlow, IAudioClient, IMMDevice, IMMDeviceEnumerator,
    MMDeviceEnumerator, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
    DEVICE_STATE_ACTIVE, DEVICE_STATE_DISABLED, WAVEFORMATEX,
};
use windows::Win32::System::Com::StructuredStorage::{PropVariantToStringAlloc, PROPVARIANT};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
    STGM_READ, STGM_READWRITE,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum SonarPin {
    Game,
    Chat,
    MicRender,
    MicCapture,
    Other,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EndpointInfo {
    pub id: String,
    pub name: String,
    pub flow: String,
    pub is_sonar: bool,
    pub is_virtual: bool,
    pub sonar_pin: SonarPin,
    pub volume: f32,
    pub muted: bool,
    pub peak: f32,
    pub mix_format: String,
    pub probe_status: String,
}

pub fn init_com() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
}

/// Sets the Windows default playback endpoint (Console + Multimedia roles) via `IPolicyConfig`.
pub fn set_default_playback_device(device_id: &str) {
    set_policy_default(device_id, &[0, 1]);
}

/// Sets the Windows default communications endpoint (role 2) via `IPolicyConfig`.
pub fn set_default_communications_device(device_id: &str) {
    set_policy_default(device_id, &[2]);
}

fn set_policy_default(device_id: &str, roles: &[u32]) {
    const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
    const IID_IPOLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);

    #[repr(C)]
    struct IPolicyConfigVtbl {
        base: windows::core::IUnknown_Vtbl,
        get_mix_format: usize,
        get_device_format: usize,
        reset_device_format: usize,
        set_device_format: usize,
        get_processing_period: usize,
        set_processing_period: usize,
        get_share_mode: usize,
        set_share_mode: usize,
        get_property_value: usize,
        set_property_value: usize,
        set_default_endpoint: unsafe extern "system" fn(*mut std::ffi::c_void, PCWSTR, u32) -> HRESULT,
        set_endpoint_visibility: usize,
    }

    unsafe {
        let Ok(policy_unk): Result<windows::core::IUnknown, _> =
            CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL)
        else {
            return;
        };
        let mut policy_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        if policy_unk
            .query(&IID_IPOLICY_CONFIG, &mut policy_ptr)
            .is_err()
            || policy_ptr.is_null()
        {
            return;
        }
        let vtbl = &*(*(policy_ptr as *const *const IPolicyConfigVtbl));
        let wide: Vec<u16> = device_id.encode_utf16().chain(std::iter::once(0)).collect();
        for &role in roles {
            let _ = (vtbl.set_default_endpoint)(policy_ptr, PCWSTR(wide.as_ptr()), role);
        }
        (vtbl.base.Release)(policy_ptr);
    }
}

pub fn set_endpoint_visibility(device_id: &str, visible: bool) {
    const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
    const IID_IPOLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);

    #[repr(C)]
    struct IPolicyConfigVtbl {
        base: windows::core::IUnknown_Vtbl,
        get_mix_format: usize,
        get_device_format: usize,
        reset_device_format: usize,
        set_device_format: usize,
        get_processing_period: usize,
        set_processing_period: usize,
        get_share_mode: usize,
        set_share_mode: usize,
        get_property_value: usize,
        set_property_value: usize,
        set_default_endpoint: usize,
        set_endpoint_visibility:
            unsafe extern "system" fn(*mut std::ffi::c_void, PCWSTR, i32) -> HRESULT,
    }

    unsafe {
        let Ok(policy_unk): Result<windows::core::IUnknown, _> =
            CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL)
        else {
            return;
        };
        let mut policy_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        if policy_unk
            .query(&IID_IPOLICY_CONFIG, &mut policy_ptr)
            .is_err()
            || policy_ptr.is_null()
        {
            return;
        }
        let vtbl = &*(*(policy_ptr as *const *const IPolicyConfigVtbl));
        let wide: Vec<u16> = device_id.encode_utf16().chain(std::iter::once(0)).collect();
        let _ = (vtbl.set_endpoint_visibility)(
            policy_ptr,
            PCWSTR(wide.as_ptr()),
            if visible { 1 } else { 0 },
        );
        (vtbl.base.Release)(policy_ptr);
    }
}

pub fn rename_endpoint(device_id: &str, new_name: &str) -> Result<(), String> {
    const PKEY_DEVICE_DESC: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 2,
    };

    #[repr(C)]
    struct RawPropVariant {
        vt: u16,
        r1: u16,
        r2: u16,
        r3: u16,
        val: *const u16,
        extra: usize,
    }

    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| format!("Enumerator: {e}"))?;
        let wide_id: Vec<u16> = device_id.encode_utf16().chain(std::iter::once(0)).collect();
        let device = enumerator
            .GetDevice(PCWSTR(wide_id.as_ptr()))
            .map_err(|e| format!("GetDevice: {e}"))?;
        let store = device
            .OpenPropertyStore(STGM_READWRITE)
            .map_err(|e| format!("OpenPropertyStore(RW): {e}"))?;

        let wide_name: Vec<u16> = new_name.encode_utf16().chain(std::iter::once(0)).collect();
        let raw = RawPropVariant {
            vt: 31, // VT_LPWSTR
            r1: 0,
            r2: 0,
            r3: 0,
            val: wide_name.as_ptr(),
            extra: 0,
        };
        let pv_ref: &PROPVARIANT = &*((&raw as *const RawPropVariant) as *const PROPVARIANT);
        store
            .SetValue(&PKEY_DEVICE_DESC, pv_ref)
            .map_err(|e| format!("SetValue: {e}"))?;
        store.Commit().map_err(|e| format!("Commit: {e}"))?;
    }
    Ok(())
}

/// Renames VB-Audio virtual cables to `RSS Game` / `RSS Chat`, hides the extra `CABLE Input` pin,
/// and sets default playback / communications roles.
pub fn configure_virtual_cables() -> Result<(), String> {
    let list = list_endpoints(true)?;

    if let Some(game) = list
        .iter()
        .find(|e| e.flow == "Render" && (e.name.contains("RSS Game") || e.name.contains("Hi-Fi Cable Input")))
    {
        if !game.name.starts_with("RSS Game") {
            rename_endpoint(&game.id, "RSS Game")?;
        }
        set_endpoint_visibility(&game.id, true);
        set_default_playback_device(&game.id);
        set_endpoint_volume(&game.id, 1.0);
        set_endpoint_mute(&game.id, false);
    }

    if let Some(chat) = list
        .iter()
        .find(|e| e.flow == "Render" && (e.name.contains("RSS Chat") || e.name.contains("CABLE In 16ch")))
    {
        if !chat.name.starts_with("RSS Chat") {
            rename_endpoint(&chat.id, "RSS Chat")?;
        }
        set_endpoint_visibility(&chat.id, true);
        set_default_communications_device(&chat.id);
        set_endpoint_volume(&chat.id, 1.0);
        set_endpoint_mute(&chat.id, false);
    }

    // Hide duplicate 2ch pin `CABLE Input` so only RSS Game & RSS Chat appear in Windows
    for dup in list
        .iter()
        .filter(|e| e.flow == "Render" && e.name.starts_with("CABLE Input (VB-Audio"))
    {
        set_endpoint_visibility(&dup.id, false);
    }

    Ok(())
}

/// Restores Windows default playback & communications devices to a physical (non-virtual) render endpoint.
pub fn restore_default_physical_playback() {
    let Ok(list) = list_endpoints(false) else {
        return;
    };
    let candidate = list
        .iter()
        .find(|e| e.flow == "Render" && !e.is_virtual && e.name.contains("Headphones"))
        .or_else(|| {
            list.iter()
                .find(|e| e.flow == "Render" && !e.is_virtual && e.name.contains("S/PDIF"))
        })
        .or_else(|| list.iter().find(|e| e.flow == "Render" && !e.is_virtual));
    if let Some(ep) = candidate {
        set_default_playback_device(&ep.id);
        set_default_communications_device(&ep.id);
    }
}

/// Re-enables any disabled `SteelSeries Sonar` virtual endpoints via Windows `IPolicyConfig`.
pub fn enable_sonar_endpoints() {
    const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
    const IID_IPOLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);

    #[repr(C)]
    struct IPolicyConfigVtbl {
        base: windows::core::IUnknown_Vtbl,
        get_mix_format: usize,
        get_device_format: usize,
        reset_device_format: usize,
        set_device_format: usize,
        get_processing_period: usize,
        set_processing_period: usize,
        get_share_mode: usize,
        set_share_mode: usize,
        get_property_value: usize,
        set_property_value: usize,
        set_default_endpoint: usize,
        set_endpoint_visibility:
            unsafe extern "system" fn(*mut std::ffi::c_void, PCWSTR, i32) -> HRESULT,
    }

    unsafe {
        let Ok(enumerator): Result<IMMDeviceEnumerator, _> =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return;
        };
        let Ok(collection) = enumerator.EnumAudioEndpoints(eAll, DEVICE_STATE_DISABLED) else {
            return;
        };
        let count = collection.GetCount().unwrap_or(0);
        let Ok(policy_unk): Result<windows::core::IUnknown, _> =
            CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL)
        else {
            return;
        };
        let mut policy_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        if policy_unk
            .query(&IID_IPOLICY_CONFIG, &mut policy_ptr)
            .is_err()
            || policy_ptr.is_null()
        {
            return;
        }

        let vtbl = &*(*(policy_ptr as *const *const IPolicyConfigVtbl));
        for idx in 0..count {
            let Ok(device) = collection.Item(idx) else {
                continue;
            };
            let Some(pin) = get_device_pin(&device) else {
                continue;
            };
            let is_core_sonar = pin.ends_with("\\game_wave_speaker")
                || pin.ends_with("\\chat_wave_speaker")
                || pin.ends_with("\\chat_capture_wave");
            if is_core_sonar {
                if let Some(id) = get_device_id(&device) {
                    let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
                    let _ = (vtbl.set_endpoint_visibility)(policy_ptr, PCWSTR(wide.as_ptr()), 1);
                }
            }
        }
        (vtbl.base.Release)(policy_ptr);
    }
}

pub fn list_endpoints(probe_streams: bool) -> Result<Vec<EndpointInfo>, String> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| format!("CoCreateInstance(MMDeviceEnumerator): {e}"))?;

        let mut out = Vec::new();
        for (flow, flow_label) in [(eRender, "Render"), (eCapture, "Capture")] {
            let collection = enumerator
                .EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)
                .map_err(|e| format!("EnumAudioEndpoints({flow_label}): {e}"))?;
            let count = collection.GetCount().map_err(|e| format!("GetCount: {e}"))?;

            for idx in 0..count {
                let Ok(device) = collection.Item(idx) else {
                    continue;
                };
                let id = get_device_id(&device).unwrap_or_default();
                let name = get_friendly_name(&device).unwrap_or_else(|| "<unknown>".into());
                let pin_str = get_device_pin(&device).unwrap_or_default();
                let sonar_pin = classify_sonar_pin(&pin_str, flow_label);
                let is_sonar = sonar_pin != SonarPin::Other || name.contains("SteelSeries Sonar");
                let is_virtual = is_sonar || name.contains("VB-Audio") || name.contains("RSS ");

                let (volume, muted) = get_volume_state(&device);
                let peak = get_peak(&device);

                let (mix_format, probe_status) = if probe_streams && is_sonar {
                    probe_wasapi(&device, flow)
                } else {
                    (String::new(), String::new())
                };

                out.push(EndpointInfo {
                    id,
                    name,
                    flow: flow_label.to_string(),
                    is_sonar,
                    is_virtual,
                    sonar_pin,
                    volume,
                    muted,
                    peak,
                    mix_format,
                    probe_status,
                });
            }
        }
        Ok(out)
    }
}

pub fn set_endpoint_volume(device_id: &str, volume: f32) {
    unsafe {
        let Ok(enumerator): Result<IMMDeviceEnumerator, _> =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return;
        };
        let wide: Vec<u16> = device_id.encode_utf16().chain(std::iter::once(0)).collect();
        let Ok(device) = enumerator.GetDevice(PCWSTR(wide.as_ptr())) else {
            return;
        };
        if let Ok(vol) = device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
            let _ = vol.SetMasterVolumeLevelScalar(volume.clamp(0.0, 1.0), std::ptr::null());
        }
    }
}

pub fn set_endpoint_mute(device_id: &str, muted: bool) {
    unsafe {
        let Ok(enumerator): Result<IMMDeviceEnumerator, _> =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return;
        };
        let wide: Vec<u16> = device_id.encode_utf16().chain(std::iter::once(0)).collect();
        let Ok(device) = enumerator.GetDevice(PCWSTR(wide.as_ptr())) else {
            return;
        };
        if let Ok(vol) = device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
            let _ = vol.SetMute(muted, std::ptr::null());
        }
    }
}

unsafe fn get_device_id(device: &IMMDevice) -> Option<String> {
    let pwstr = unsafe { device.GetId().ok()? };
    let s = unsafe { pwstr_to_string(pwstr.0) };
    unsafe { CoTaskMemFree(Some(pwstr.0 as *const _)) };
    Some(s)
}

unsafe fn get_friendly_name(device: &IMMDevice) -> Option<String> {
    unsafe { get_prop_string(device, &PKEY_Device_FriendlyName) }
}

unsafe fn get_device_pin(device: &IMMDevice) -> Option<String> {
    // Immutable KS endpoint device path (e.g. ...#0000#{...}\game_wave_speaker)
    const PKEY_AUDIO_ENDPOINT_ASSOCIATION: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x233164c8_1b2c_4c7d_bc68_b671687a2567),
        pid: 1,
    };
    unsafe { get_prop_string(device, &PKEY_AUDIO_ENDPOINT_ASSOCIATION) }
}

unsafe fn get_prop_string(device: &IMMDevice, key: &PROPERTYKEY) -> Option<String> {
    let store = unsafe { device.OpenPropertyStore(STGM_READ).ok()? };
    let prop = unsafe { store.GetValue(key).ok()? };
    let pwstr = unsafe { PropVariantToStringAlloc(&prop).ok()? };
    let s = unsafe { pwstr_to_string(pwstr.0) };
    unsafe { CoTaskMemFree(Some(pwstr.0 as *const _)) };
    Some(s)
}

fn classify_sonar_pin(pin: &str, flow: &str) -> SonarPin {
    if pin.ends_with("\\game_wave_speaker") {
        SonarPin::Game
    } else if pin.ends_with("\\chat_wave_speaker") {
        SonarPin::Chat
    } else if pin.ends_with("\\chat_capture_wave") {
        if flow == "Render" {
            SonarPin::MicRender
        } else {
            SonarPin::MicCapture
        }
    } else {
        SonarPin::Other
    }
}

unsafe fn pwstr_to_string(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    unsafe {
        while *ptr.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(ptr, len);
        OsString::from_wide(slice).to_string_lossy().into_owned()
    }
}

unsafe fn get_volume_state(device: &IMMDevice) -> (f32, bool) {
    let Ok(vol) = (unsafe { device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }) else {
        return (0.0, false);
    };
    let level = unsafe { vol.GetMasterVolumeLevelScalar().unwrap_or(0.0) };
    let muted = unsafe { vol.GetMute().map(|b| b.as_bool()).unwrap_or(false) };
    (level, muted)
}

unsafe fn get_peak(device: &IMMDevice) -> f32 {
    let Ok(meter) = (unsafe { device.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None) }) else {
        return 0.0;
    };
    unsafe { meter.GetPeakValue().unwrap_or(0.0) }
}

unsafe fn probe_wasapi(device: &IMMDevice, flow: EDataFlow) -> (String, String) {
    let client: IAudioClient = match unsafe { device.Activate(CLSCTX_ALL, None) } {
        Ok(c) => c,
        Err(e) => return (String::new(), format!("Activate err: {e}")),
    };

    let fmt_ptr: *mut WAVEFORMATEX = match unsafe { client.GetMixFormat() } {
        Ok(p) => p,
        Err(e) => return (String::new(), format!("GetMixFormat err: {e}")),
    };

    let fmt_desc = unsafe {
        let f = &*fmt_ptr;
        let ch = f.nChannels;
        let hz = f.nSamplesPerSec;
        let bits = f.wBitsPerSample;
        format!("{hz} Hz / {ch} ch / {bits}-bit")
    };

    let flags = if flow == eRender {
        AUDCLNT_STREAMFLAGS_LOOPBACK
    } else {
        0
    };

    // 20 ms shared buffer in 100-ns units
    let buffer_duration = 200_000i64;
    let init_res = unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            flags,
            buffer_duration,
            0,
            fmt_ptr,
            None,
        )
    };
    unsafe { CoTaskMemFree(Some(fmt_ptr as *const _)) };

    let status = match init_res {
        Ok(()) => {
            if flow == eRender {
                "WASAPI Loopback OK".to_string()
            } else {
                "WASAPI Capture OK".to_string()
            }
        }
        Err(e) => format!("Initialize err: {e}"),
    };

    (fmt_desc, status)
}
