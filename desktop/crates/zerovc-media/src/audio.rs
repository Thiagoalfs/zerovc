use serde::Serialize;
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
