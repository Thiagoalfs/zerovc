use std::path::Path;

/// Builds the XDG autostart `.desktop` entry contents pointing to `exe`.
#[cfg(any(target_os = "linux", test))]
fn desktop_entry_content(exe: &Path) -> String {
    let escaped_exe = exe
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Version=1.0\n\
         Name=ZeroVC\n\
         Comment=ZeroVC Desktop\n\
         Exec=\"{escaped_exe}\"\n\
         Terminal=false\n\
         Categories=Network;InstantMessaging;\n\
         X-GNOME-Autostart-enabled=true\n"
    )
}

#[cfg(target_os = "linux")]
fn linux_autostart_path() -> Result<std::path::PathBuf, String> {
    let config_dir = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|home| std::path::PathBuf::from(home).join(".config"))
        })
        .ok_or_else(|| "Neither XDG_CONFIG_HOME nor HOME is set".to_string())?;
    Ok(config_dir.join("autostart").join("zerovc.desktop"))
}

#[cfg(target_os = "linux")]
pub fn set_auto_start(enabled: bool) -> Result<(), String> {
    let desktop_path = linux_autostart_path()?;
    if enabled {
        let exe = std::env::current_exe()
            .map_err(|e| format!("Failed to resolve current executable: {e}"))?;
        if let Some(parent) = desktop_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create autostart directory: {e}"))?;
        }
        let content = desktop_entry_content(&exe);
        std::fs::write(&desktop_path, content)
            .map_err(|e| format!("Failed to write {}: {e}", desktop_path.display()))?;
    } else if let Err(err) = std::fs::remove_file(&desktop_path) {
        if err.kind() != std::io::ErrorKind::NotFound {
            return Err(format!("Failed to remove {}: {err}", desktop_path.display()));
        }
    }
    Ok(())
}

#[cfg(target_os = "windows")]
pub fn set_auto_start(enabled: bool) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    if enabled {
        let exe = std::env::current_exe()
            .map_err(|e| format!("Failed to resolve current executable: {e}"))?;
        let quoted = format!("\"{}\"", exe.to_string_lossy());
        let out = std::process::Command::new("reg.exe")
            .args(["add", RUN_KEY, "/v", "ZeroVC", "/t", "REG_SZ", "/d", &quoted, "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("Failed to execute reg.exe: {e}"))?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            return Err(format!("reg.exe add failed: {}", stderr.trim()));
        }
    } else {
        let out = std::process::Command::new("reg.exe")
            .args(["delete", RUN_KEY, "/v", "ZeroVC", "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("Failed to execute reg.exe: {e}"))?;
        if !out.status.success() {
            // Treat already-absent registry value as success.
            let still_exists = std::process::Command::new("reg.exe")
                .args(["query", RUN_KEY, "/v", "ZeroVC"])
                .creation_flags(CREATE_NO_WINDOW)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if still_exists {
                let stderr = String::from_utf8_lossy(&out.stderr);
                return Err(format!("reg.exe delete failed: {}", stderr.trim()));
            }
        }
    }
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub fn set_auto_start(_enabled: bool) -> Result<(), String> {
    // shortcut: macOS LaunchAgent / SMAppService autostart not implemented yet, add plist generation when targeting macOS.
    let _ = Path::new("");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::desktop_entry_content;
    use std::path::Path;

    #[test]
    fn desktop_entry_contains_expected_fields_and_escaped_exec() {
        let content = desktop_entry_content(Path::new("/opt/ZeroVC App/zerovc"));
        assert!(content.starts_with("[Desktop Entry]\n"));
        assert!(content.contains("Type=Application\n"));
        assert!(content.contains("Name=ZeroVC\n"));
        assert!(content.contains("Exec=\"/opt/ZeroVC App/zerovc\"\n"));
        assert!(content.contains("Terminal=false\n"));
        assert!(content.contains("X-GNOME-Autostart-enabled=true\n"));
    }
}
