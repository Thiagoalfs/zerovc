use serde::Serialize;
use std::path::PathBuf;
use tauri::{AppHandle, Manager};
#[cfg(target_os = "linux")]
use tokio::process::Command;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AudioSinkInfo {
    pub id: String,
    pub name: String,
    pub driver: String,
    pub state: String,
}

pub fn resolve_audio_capture_binary(app: &AppHandle) -> Option<PathBuf> {
    let binary_name = "zerovc-audio-capture.exe";
    let mut candidates = Vec::new();
    if let Ok(res_dir) = app.path().resource_dir() {
        candidates.push(res_dir.join("_up_").join("native").join("bin").join(binary_name));
        candidates.push(res_dir.join("native").join("bin").join(binary_name));
        candidates.push(res_dir.join("bin").join(binary_name));
        candidates.push(res_dir.join(binary_name));
    }
    if let Ok(exe_dir) = std::env::current_exe().map(|p| p.parent().map(|d| d.to_path_buf())) {
        if let Some(dir) = exe_dir {
            candidates.push(dir.join("_up_").join("native").join("bin").join(binary_name));
            candidates.push(dir.join("native").join("bin").join(binary_name));
            candidates.push(dir.join("bin").join(binary_name));
            candidates.push(dir.join(binary_name));
        }
    }
    candidates.push(PathBuf::from("native/bin").join(binary_name));
    candidates.push(PathBuf::from("../native/bin").join(binary_name));

    candidates.into_iter().find(|p| p.exists())
}

pub fn parse_pactl_sinks(stdout: &str) -> Vec<AudioSinkInfo> {
    stdout
        .lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.split('\t').collect();
            if parts.len() >= 2 {
                Some(AudioSinkInfo {
                    id: parts[0].trim().to_string(),
                    name: parts[1].trim().to_string(),
                    driver: parts.get(2).map(|s| s.trim().to_string()).unwrap_or_default(),
                    state: parts.last().map(|s| s.trim().to_string()).unwrap_or_default(),
                })
            } else {
                None
            }
        })
        .collect()
}

pub async fn list_audio_sinks() -> Result<Vec<AudioSinkInfo>, String> {
    #[cfg(target_os = "linux")]
    {
        let output = Command::new("pactl")
            .args(["list", "short", "sinks"])
            .output()
            .await
            .map_err(|e| format!("Failed to run pactl: {e}"))?;
        if !output.status.success() {
            return Err("pactl list short sinks failed".to_string());
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        Ok(parse_pactl_sinks(&stdout))
    }
    #[cfg(not(target_os = "linux"))]
    {
        Ok(Vec::new())
    }
}

pub async fn set_default_audio_sink(sink_name: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let status = Command::new("pactl")
            .args(["set-default-sink", sink_name])
            .status()
            .await
            .map_err(|e| format!("Failed to run pactl set-default-sink: {e}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("pactl set-default-sink exited with {status}"))
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = sink_name;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_pactl_sinks() {
        let sample = "42\talsa_output.pci-0000_00_1f.3.analog-stereo\tPipeWire\ts16le 2ch 48000Hz\tRUNNING\n\
                      43\talsa_output.usb-Headset.analog-stereo\tPipeWire\ts16le 2ch 48000Hz\tSUSPENDED\n";
        let sinks = parse_pactl_sinks(sample);
        assert_eq!(sinks.len(), 2);
        assert_eq!(sinks[0].id, "42");
        assert_eq!(sinks[0].name, "alsa_output.pci-0000_00_1f.3.analog-stereo");
        assert_eq!(sinks[0].state, "RUNNING");
        assert_eq!(sinks[1].id, "43");
        assert_eq!(sinks[1].state, "SUSPENDED");
    }
}
