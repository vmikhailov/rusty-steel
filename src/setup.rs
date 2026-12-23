use crate::audio::{self, EndpointInfo};
use serde::{Deserialize, Serialize};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn silent_cmd(program: &str) -> Command {
    let mut cmd = Command::new(program);
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SetupStatus {
    pub has_game_cable: bool,
    pub has_chat_cable: bool,
    pub has_duplicate_pin: bool,
    pub game_renamed: bool,
    pub chat_renamed: bool,
    pub has_sonar: bool,
}

impl SetupStatus {
    pub fn from_endpoints(endpoints: &[EndpointInfo]) -> Self {
        let game = endpoints.iter().find(|e| {
            e.flow == "Render"
                && (e.name.contains("RSS Game") || e.name.contains("Hi-Fi Cable Input"))
        });
        let chat = endpoints.iter().find(|e| {
            e.flow == "Render"
                && (e.name.contains("RSS Chat") || e.name.contains("CABLE In 16ch"))
        });
        let has_duplicate_pin = endpoints
            .iter()
            .any(|e| e.flow == "Render" && e.name.starts_with("CABLE Input (VB-Audio"));

        let has_sonar = endpoints.iter().any(|e| e.is_sonar);

        Self {
            has_game_cable: game.is_some(),
            has_chat_cable: chat.is_some(),
            has_duplicate_pin,
            game_renamed: game.map(|e| e.name.starts_with("RSS Game")).unwrap_or(false),
            chat_renamed: chat.map(|e| e.name.starts_with("RSS Chat")).unwrap_or(false),
            has_sonar,
        }
    }

    pub fn is_ready(&self) -> bool {
        self.has_game_cable && self.has_chat_cable
    }

    pub fn is_fully_configured(&self) -> bool {
        self.is_ready() && self.game_renamed && self.chat_renamed && !self.has_duplicate_pin
    }
}

pub fn install_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Programs").join("RustySteel"))
}

pub fn installed_exe_path() -> Option<PathBuf> {
    install_dir().map(|d| d.join("rusty-steel.exe"))
}

pub fn is_installed_in_app_dir() -> bool {
    installed_exe_path().map(|p| p.exists()).unwrap_or(false)
}

/// Returns true if the running binary is already the installed binary, or has identical contents.
pub fn is_installed_binary_current() -> bool {
    let Ok(cur) = std::env::current_exe() else {
        return false;
    };
    let Some(target) = installed_exe_path() else {
        return false;
    };
    if !target.exists() {
        return false;
    }
    if cur
        .canonicalize()
        .ok()
        .zip(target.canonicalize().ok())
        .map(|(a, b)| a == b)
        .unwrap_or(false)
    {
        return true;
    }
    files_equal(&cur, &target)
}

fn files_equal(a: &std::path::Path, b: &std::path::Path) -> bool {
    use std::io::Read;
    let Ok(ma) = std::fs::metadata(a) else {
        return false;
    };
    let Ok(mb) = std::fs::metadata(b) else {
        return false;
    };
    if ma.len() != mb.len() {
        return false;
    }
    let (Ok(mut fa), Ok(mut fb)) = (std::fs::File::open(a), std::fs::File::open(b)) else {
        return false;
    };
    let mut ba = [0u8; 65536];
    let mut bb = [0u8; 65536];
    loop {
        let Ok(na) = fa.read(&mut ba) else {
            return false;
        };
        let Ok(nb) = fb.read(&mut bb) else {
            return false;
        };
        if na != nb {
            return false;
        }
        if na == 0 {
            return true;
        }
        if ba[..na] != bb[..nb] {
            return false;
        }
    }
}

fn start_menu_shortcut_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| {
        PathBuf::from(d)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Rusty Steel.lnk")
    })
}

/// Copies the running binary into `%LOCALAPPDATA%\Programs\RustySteel\rusty-steel.exe`
/// and creates a Start Menu shortcut.
pub fn ensure_installed_and_shortcut() -> Result<PathBuf, String> {
    let cur = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let target = installed_exe_path().ok_or_else(|| "LOCALAPPDATA not set".to_string())?;
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create_dir_all: {e}"))?;
    }

    let same_path = cur
        .canonicalize()
        .ok()
        .zip(target.canonicalize().ok())
        .map(|(a, b)| a == b)
        .unwrap_or(false);
    if !same_path {
        // Windows allows renaming a running .exe even when it cannot be overwritten in-place.
        if target.exists() {
            let old = target.with_extension("exe.old");
            let _ = std::fs::remove_file(&old);
            if std::fs::copy(&cur, &target).is_err() {
                let _ = std::fs::rename(&target, &old);
                std::fs::copy(&cur, &target)
                    .map_err(|e| format!("Copy to {}: {e}", target.display()))?;
            }
        } else {
            std::fs::copy(&cur, &target)
                .map_err(|e| format!("Copy to {}: {e}", target.display()))?;
        }
    }

    if let Some(lnk) = start_menu_shortcut_path() {
        let tgt_s = target.to_string_lossy().replace('\'', "''");
        let lnk_s = lnk.to_string_lossy().replace('\'', "''");
        let ps = format!(
            "$ws = New-Object -ComObject WScript.Shell; \
             $sc = $ws.CreateShortcut('{lnk_s}'); \
             $sc.TargetPath = '{tgt_s}'; \
             $sc.WorkingDirectory = Split-Path '{tgt_s}'; \
             $sc.IconLocation = '{tgt_s},0'; \
             $sc.Description = 'Rusty Steel Audio Mixer'; \
             $sc.Save()"
        );
        let _ = silent_cmd("powershell.exe")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps])
            .status();
    }

    // Register App Paths so launchers (Command Palette, Win+R, Start) find rusty-steel.exe immediately
    let app_paths = r"HKCU\Software\Microsoft\Windows\CurrentVersion\App Paths\rusty-steel.exe";
    let tgt_str = target.to_string_lossy().to_string();
    let dir_str = target
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let _ = silent_cmd("reg.exe")
        .args(["add", app_paths, "/ve", "/t", "REG_SZ", "/d", &tgt_str, "/f"])
        .output();
    let _ = silent_cmd("reg.exe")
        .args(["add", app_paths, "/v", "Path", "/t", "REG_SZ", "/d", &dir_str, "/f"])
        .output();

    // Register in Windows Installed Apps (Apps & Features)
    let uninst_key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\RustySteel";
    let display_icon = format!("{tgt_str},0");
    let uninst_cmd = format!("\"{tgt_str}\" --uninstall");
    for (name, ty, val) in [
        ("DisplayName", "REG_SZ", "Rusty Steel"),
        ("DisplayVersion", "REG_SZ", env!("CARGO_PKG_VERSION")),
        ("Publisher", "REG_SZ", "Viacheslav Mikhailov"),
        ("DisplayIcon", "REG_SZ", display_icon.as_str()),
        ("InstallLocation", "REG_SZ", dir_str.as_str()),
        ("UninstallString", "REG_SZ", uninst_cmd.as_str()),
        ("NoModify", "REG_DWORD", "1"),
        ("NoRepair", "REG_DWORD", "1"),
    ] {
        let _ = silent_cmd("reg.exe")
            .args(["add", uninst_key, "/v", name, "/t", ty, "/d", val, "/f"])
            .output();
    }

    Ok(target)
}

fn run_elevated_action(arg: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let exe_str = exe.to_string_lossy().replace('\'', "''");
    let ps_cmd = format!(
        "Start-Process -FilePath '{exe_str}' -ArgumentList '{arg}' -Verb RunAs -Wait"
    );
    let status = silent_cmd("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps_cmd])
        .status()
        .map_err(|e| format!("Failed to spawn UAC prompt: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("Setup exited with code {:?}", status.code()))
    }
}

/// Launches the current executable with `--setup` elevated via UAC.
pub fn run_elevated_setup() -> Result<(), String> {
    run_elevated_action("--setup")
}

/// Launches the current executable with `--uninstall` elevated via UAC.
pub fn run_elevated_uninstall() -> Result<(), String> {
    run_elevated_action("--uninstall")
}

/// Runs inside the elevated `--setup` process: installs missing VB-Audio drivers and configures names.
pub fn run_setup_cli() -> Result<(), String> {
    audio::init_com();
    let endpoints = audio::list_endpoints(true)?;
    let st = SetupStatus::from_endpoints(&endpoints);

    if st.has_sonar {
        return Err(
            "SteelSeries Sonar virtual devices detected. Uninstall SteelSeries GG first to avoid audio routing conflicts."
                .to_string(),
        );
    }

    if !st.has_game_cable || !st.has_chat_cable {
        install_missing_vbaudio(!st.has_chat_cable, !st.has_game_cable)?;
        std::thread::sleep(std::time::Duration::from_secs(2));
    }

    audio::configure_virtual_cables()
}

/// Runs inside the elevated `--uninstall` process: removes VB-Audio drivers, restores defaults, and cleans shortcuts.
pub fn run_uninstall_cli() -> Result<(), String> {
    audio::init_com();
    audio::restore_default_physical_playback();

    let ps = r#"
$raw = (pnputil /enum-drivers) -join "`n"
$blocks = $raw -split "`r?`n\s*`r?`n"
foreach ($b in $blocks) {
    if ($b -match 'Provider Name\s*:\s*VB-Audio Software' -and $b -match 'Published Name\s*:\s*(oem\d+\.inf)') {
        $inf = $Matches[1]
        pnputil /delete-driver $inf /uninstall /force | Out-Null
    }
}
Get-PnpDevice -Class MEDIA,AudioEndpoint -PresentOnly -ErrorAction SilentlyContinue |
    Where-Object { $_.FriendlyName -like '*VB-Audio*' } |
    ForEach-Object { pnputil /remove-device $_.InstanceId | Out-Null }
Stop-Service Audiosrv -Force -ErrorAction SilentlyContinue
Restart-Service AudioEndpointBuilder -Force -ErrorAction SilentlyContinue
Start-Service Audiosrv -ErrorAction SilentlyContinue
"#;
    let status = silent_cmd("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", ps])
        .status()
        .map_err(|e| format!("Driver uninstall failed: {e}"))?;

    let _ = set_autostart_enabled(false);
    let _ = silent_cmd("reg.exe")
        .args([
            "delete",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\App Paths\rusty-steel.exe",
            "/f",
        ])
        .output();
    let _ = silent_cmd("reg.exe")
        .args([
            "delete",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\RustySteel",
            "/f",
        ])
        .output();
    if let Some(lnk) = start_menu_shortcut_path() {
        let _ = std::fs::remove_file(lnk);
    }

    if status.success() {
        Ok(())
    } else {
        Err(format!("Uninstall returned {:?}", status.code()))
    }
}

pub fn is_autostart_enabled() -> bool {
    silent_cmd("reg.exe")
        .args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            "RustySteel",
        ])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

pub fn set_autostart_enabled(enable: bool) -> Result<(), String> {
    let run_key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    // Clean up legacy Run value if present
    let _ = silent_cmd("reg.exe")
        .args(["delete", run_key, "/v", "RustSteelSeries", "/f"])
        .output();

    if enable {
        let target = installed_exe_path()
            .filter(|p| p.exists())
            .or_else(|| std::env::current_exe().ok())
            .ok_or_else(|| "Cannot resolve exe path".to_string())?;
        let val = format!("\"{}\"", target.to_string_lossy());
        let out = silent_cmd("reg.exe")
            .args(["add", run_key, "/v", "RustySteel", "/t", "REG_SZ", "/d", &val, "/f"])
            .output()
            .map_err(|e| format!("reg add: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    } else {
        let _ = silent_cmd("reg.exe")
            .args(["delete", run_key, "/v", "RustySteel", "/f"])
            .output();
        Ok(())
    }
}

fn install_missing_vbaudio(need_vbcable: bool, need_hifi: bool) -> Result<(), String> {
    let mut script = String::from(
        "$dir = Join-Path $env:TEMP 'rusty-steel-setup'; New-Item -ItemType Directory -Path $dir -Force | Out-Null;",
    );
    if need_vbcable {
        script.push_str(
            "$z1 = Join-Path $dir 'vbcable46.zip'; \
             Invoke-WebRequest -Uri 'https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip' -OutFile $z1; \
             Expand-Archive -Path $z1 -DestinationPath (Join-Path $dir 'vb46') -Force; \
             Start-Process -FilePath (Join-Path $dir 'vb46\\VBCABLE_Setup_x64.exe') -ArgumentList '-i','-h' -Wait;",
        );
    }
    if need_hifi {
        script.push_str(
            "$z2 = Join-Path $dir 'hifi1007.zip'; \
             Invoke-WebRequest -Uri 'https://download.vb-audio.com/Download_CABLE/HiFiCableAsioBridgeSetup_v1007.zip' -OutFile $z2; \
             Expand-Archive -Path $z2 -DestinationPath (Join-Path $dir 'hifi') -Force; \
             Start-Process -FilePath (Join-Path $dir 'hifi\\HiFiCableAsioBridgeSetup.exe') -ArgumentList '-i','-h' -Wait;",
        );
    }

    let status = silent_cmd("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &script])
        .status()
        .map_err(|e| format!("Driver install failed: {e}"))?;

    if status.success() {
        Ok(())
    } else {
        Err(format!("Driver installer returned {:?}", status.code()))
    }
}
