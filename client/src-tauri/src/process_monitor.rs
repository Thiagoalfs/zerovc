use serde::Serialize;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use tauri::{AppHandle, Emitter};
use tokio::sync::Mutex;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct DetectedActivity {
    #[serde(rename = "type")]
    pub activity_type: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
    pub start_time: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StreamerSoftwareStatus {
    pub running_apps: Vec<String>,
}

struct KnownGameEntry {
    processes: &'static [&'static str],
    name: &'static str,
    activity_type: &'static str,
}

const KNOWN_GAMES_AND_APPS: &[KnownGameEntry] = &[
    KnownGameEntry {
        processes: &[
            "minecraft.exe",
            "bedrock_server.exe",
            "minecraft.windows.exe",
            "minecraft-launcher",
            "prismlauncher",
            "hmcl",
        ],
        name: "Minecraft",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &[
            "leagueclient.exe",
            "leagueclientux.exe",
            "league of legends.exe",
        ],
        name: "League of Legends",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["valorant.exe", "valorant-win64-shipping.exe"],
        name: "VALORANT",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["tftclient.exe", "tftclient-win64-shipping.exe"],
        name: "Teamfight Tactics",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["cs2.exe", "csgo.exe", "cs2", "csgo_linux64"],
        name: "Counter-Strike 2",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["gta5.exe", "fivem.exe", "fivem_b2699_gtaprocess.exe"],
        name: "Grand Theft Auto V",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["robloxplayerbeta.exe", "roblox.exe", "sober"],
        name: "Roblox",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["fortniteclient-win64-shipping.exe", "fortnitelauncher.exe"],
        name: "Fortnite",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["overwatch.exe"],
        name: "Overwatch 2",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["genshinimpact.exe", "yuanshen.exe"],
        name: "Genshin Impact",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["starrail.exe"],
        name: "Honkai: Star Rail",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["r5apex.exe"],
        name: "Apex Legends",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["rocketleague.exe", "rocketleague"],
        name: "Rocket League",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["cyberpunk2077.exe"],
        name: "Cyberpunk 2077",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["eldenring.exe"],
        name: "ELDEN RING",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["terraria.exe", "terraria.bin.x86_64", "terraria"],
        name: "Terraria",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["stardew valley.exe", "stardewvalley.exe", "stardewvalley", "stardew valley"],
        name: "Stardew Valley",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["dota2.exe", "dota2"],
        name: "Dota 2",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["deadbydaylight-win64-shipping.exe", "deadbydaylight.exe"],
        name: "Dead by Daylight",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["rustclient.exe", "rust"],
        name: "Rust",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["among us.exe"],
        name: "Among Us",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["osu!.exe", "osu.exe", "osu!lazer.exe", "osu!", "osu!lazer"],
        name: "osu!",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["rainbowsix.exe", "rainbowsix_vulkan.exe"],
        name: "Rainbow Six Siege",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["worldoftanks.exe"],
        name: "World of Tanks",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["warframe.x64.exe", "warframe.exe"],
        name: "Warframe",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["destiny2.exe"],
        name: "Destiny 2",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["tslgame.exe"],
        name: "PUBG: BATTLEGROUNDS",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["fallguys_client.exe"],
        name: "Fall Guys",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["brawlhalla.exe"],
        name: "Brawlhalla",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["ts4_x64.exe", "thesims4.exe"],
        name: "The Sims 4",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["factorio.exe", "factorio"],
        name: "Factorio",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["aces.exe", "aces", "warthunder"],
        name: "War Thunder",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["spotify.exe", "spotify"],
        name: "Spotify",
        activity_type: "listening",
    },
    KnownGameEntry {
        processes: &["blender.exe", "blender"],
        name: "Blender",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["photoshop.exe"],
        name: "Adobe Photoshop",
        activity_type: "playing",
    },
    KnownGameEntry {
        processes: &["code.exe", "code"],
        name: "Visual Studio Code",
        activity_type: "playing",
    },
];

const MINECRAFT_JAVA_MARKERS: &[&str] = &[
    "minecraft",
    "net.minecraft",
    "mojang",
    "fabric",
    "forge",
    "lunar",
    "badlion",
];

const IGNORED_STEAM_FOLDERS: &[&str] = &[
    "steamlinuxruntime",
    "proton",
    "steamworks shared",
    "steam controller",
    "slr",
    "sniper",
    "soldier",
    "scout",
];

struct StreamerAppEntry {
    name: &'static str,
    processes: &'static [&'static str],
}

const DEFAULT_STREAMER_APPS: &[StreamerAppEntry] = &[
    StreamerAppEntry {
        name: "OBS Studio",
        processes: &["obs64.exe", "obs32.exe", "obs.exe", "obs"],
    },
    StreamerAppEntry {
        name: "Streamlabs Desktop",
        processes: &[
            "streamlabs desktop.exe",
            "streamlabs obs.exe",
            "streamlabs.exe",
            "slobs.exe",
        ],
    },
    StreamerAppEntry {
        name: "XSplit Broadcaster",
        processes: &["xsplit.core.exe", "xsplit.exe", "xsplit.broadcaster.exe"],
    },
    StreamerAppEntry {
        name: "Twitch Studio",
        processes: &["twitchstudio.exe", "twitch studio.exe"],
    },
    StreamerAppEntry {
        name: "vMix",
        processes: &["vmix64.exe", "vmix.exe"],
    },
];

pub struct ProcessMonitorState {
    pub custom_streamer_processes: Mutex<Vec<String>>,
    pub last_running_streamer_apps: Mutex<Vec<String>>,
    pub last_detected_activity: Mutex<Option<DetectedActivity>>,
    pub has_performed_initial_scan: Mutex<bool>,
    pub system: Arc<std::sync::Mutex<System>>,
}

impl Default for ProcessMonitorState {
    fn default() -> Self {
        Self {
            custom_streamer_processes: Mutex::new(Vec::new()),
            last_running_streamer_apps: Mutex::new(Vec::new()),
            last_detected_activity: Mutex::new(None),
            has_performed_initial_scan: Mutex::new(false),
            system: Arc::new(std::sync::Mutex::new(System::new())),
        }
    }
}

#[derive(Debug, Default)]
pub struct RunningProcessSnapshot {
    pub names: HashSet<String>,
    pub java_cmdlines: Vec<String>,
    pub steam_cmdlines: Vec<String>,
}

fn extract_basename(token: &str) -> &str {
    let trimmed = token.trim().trim_matches('"').trim_matches('\'');
    trimmed
        .rsplit(|c| c == '/' || c == '\\')
        .next()
        .unwrap_or(trimmed)
}

impl RunningProcessSnapshot {
    pub fn record_process(&mut self, proc_name: &str, cmd_args: &[String]) {
        let lower_name = proc_name.to_lowercase();
        if !lower_name.is_empty() {
            self.names.insert(lower_name.clone());
        }

        if let Some(first) = cmd_args.first() {
            let base = extract_basename(first).to_lowercase();
            if !base.is_empty() {
                self.names.insert(base);
            }
        }

        let mut has_steamapps = false;
        for arg in cmd_args {
            let lower_arg = arg.to_lowercase();
            if lower_arg.contains("steamapps/common/") || lower_arg.contains("steamapps\\common\\")
            {
                has_steamapps = true;
            }
            // Capture Wine/Proton .exe targets from cmdline (overcomes Linux 15-char /proc/comm truncation)
            let base = extract_basename(arg).to_lowercase();
            if base.ends_with(".exe") {
                self.names.insert(base);
            }
        }

        if matches!(lower_name.as_str(), "java" | "javaw" | "java.exe" | "javaw.exe")
            && !cmd_args.is_empty()
        {
            self.java_cmdlines.push(cmd_args.join(" ").to_lowercase());
        }

        if has_steamapps {
            self.steam_cmdlines.push(cmd_args.join(" "));
        }
    }
}

pub fn collect_running_process_snapshot_with(sys: &mut System) -> RunningProcessSnapshot {
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::new().with_cmd(UpdateKind::OnlyIfNotSet),
    );
    let mut snap = RunningProcessSnapshot::default();
    for p in sys.processes().values() {
        let name = p.name().to_string_lossy();
        let cmd: Vec<String> = p
            .cmd()
            .iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        snap.record_process(&name, &cmd);
    }
    snap
}

pub fn collect_running_process_names_with(sys: &mut System) -> HashSet<String> {
    collect_running_process_snapshot_with(sys).names
}

pub fn collect_running_process_names() -> HashSet<String> {
    collect_running_process_names_with(&mut System::new())
}

pub fn is_any_process_running(proc_set: &HashSet<String>, targets: &[String]) -> bool {
    targets
        .iter()
        .any(|t| proc_set.contains(&t.to_lowercase().trim().to_string()))
}

pub fn detect_streamer_apps(proc_set: &HashSet<String>, custom_procs: &[String]) -> Vec<String> {
    let mut detected = Vec::new();
    for app in DEFAULT_STREAMER_APPS {
        if app.processes.iter().any(|p| proc_set.contains(*p)) {
            detected.push(app.name.to_string());
        }
    }
    for custom in custom_procs {
        let norm = custom.to_lowercase().trim().to_string();
        if !norm.is_empty() && proc_set.contains(&norm) && !detected.contains(&norm) {
            detected.push(norm);
        }
    }
    detected
}

fn extract_steam_game_name(cmdline: &str) -> Option<String> {
    let lower = cmdline.to_lowercase();
    let needle_unix = "steamapps/common/";
    let needle_win = "steamapps\\common\\";
    let (idx, needle_len) = lower
        .find(needle_unix)
        .map(|i| (i, needle_unix.len()))
        .or_else(|| lower.find(needle_win).map(|i| (i, needle_win.len())))?;

    let after = &cmdline[idx + needle_len..];
    let folder = after
        .split(|c| c == '/' || c == '\\')
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;

    let folder_lower = folder.to_lowercase();
    if IGNORED_STEAM_FOLDERS
        .iter()
        .any(|ignored| folder_lower.contains(ignored))
    {
        return None;
    }
    Some(folder.to_string())
}

pub fn detect_activity(proc_set: &HashSet<String>, now_secs: u64) -> Option<DetectedActivity> {
    let snap = RunningProcessSnapshot {
        names: proc_set.clone(),
        ..Default::default()
    };
    detect_activity_from_snapshot(&snap, now_secs)
}

pub fn detect_activity_from_snapshot(
    snap: &RunningProcessSnapshot,
    now_secs: u64,
) -> Option<DetectedActivity> {
    for item in KNOWN_GAMES_AND_APPS {
        if item.name == "OBS Studio" || item.name.to_lowercase().contains("obs") {
            continue;
        }
        let matched = item.processes.iter().any(|p| snap.names.contains(*p))
            || (item.name == "Minecraft"
                && snap.java_cmdlines.iter().any(|cmd| {
                    MINECRAFT_JAVA_MARKERS
                        .iter()
                        .any(|marker| cmd.contains(marker))
                }));
        if matched {
            let icon_url = if item.name.to_lowercase().contains("minecraft") {
                Some("/assets/minecraft.webp".to_string())
            } else {
                None
            };
            return Some(DetectedActivity {
                activity_type: item.activity_type.to_string(),
                name: item.name.to_string(),
                details: None,
                start_time: now_secs,
                icon_url,
            });
        }
    }

    // Automatic fallback for any Steam game (Linux Proton/native or Windows) under steamapps/common/<Game>/
    for cmd in &snap.steam_cmdlines {
        if let Some(game_name) = extract_steam_game_name(cmd) {
            return Some(DetectedActivity {
                activity_type: "playing".to_string(),
                name: game_name,
                details: None,
                start_time: now_secs,
                icon_url: None,
            });
        }
    }

    None
}

pub async fn scan_processes_once(app: &AppHandle, state: &Arc<ProcessMonitorState>) {
    let sys_lock = Arc::clone(&state.system);
    let snap = tokio::task::spawn_blocking(move || {
        let mut sys = sys_lock.lock().unwrap_or_else(|e| e.into_inner());
        collect_running_process_snapshot_with(&mut sys)
    })
    .await
    .unwrap_or_default();

    let custom_procs = state.custom_streamer_processes.lock().await.clone();
    let detected_streamers = detect_streamer_apps(&snap.names, &custom_procs);

    let initial_done = {
        let guard = state.has_performed_initial_scan.lock().await;
        *guard
    };

    {
        let mut last_streamers = state.last_running_streamer_apps.lock().await;
        if *last_streamers != detected_streamers || !initial_done {
            *last_streamers = detected_streamers.clone();
            let _ = app.emit(
                "streamer-software-status",
                StreamerSoftwareStatus {
                    running_apps: detected_streamers,
                },
            );
        }
    }

    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let found = detect_activity_from_snapshot(&snap, now_secs);
    let mut last_act = state.last_detected_activity.lock().await;
    match (&*last_act, &found) {
        (Some(prev), Some(curr)) if prev.name == curr.name => {
            // Keep existing start_time
        }
        (None, None) => {
            if !initial_done {
                let _ = app.emit("activity-detected", Option::<DetectedActivity>::None);
            }
        }
        (_, Some(curr)) => {
            *last_act = Some(curr.clone());
            let _ = app.emit("activity-detected", Some(curr.clone()));
        }
        (Some(_), None) => {
            *last_act = None;
            let _ = app.emit("activity-detected", Option::<DetectedActivity>::None);
        }
    }

    let mut init_guard = state.has_performed_initial_scan.lock().await;
    *init_guard = true;
}

pub fn start_background_monitor(app: AppHandle, state: Arc<ProcessMonitorState>) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        scan_processes_once(&app, &state).await;

        let mut interval = tokio::time::interval(std::time::Duration::from_secs(5));
        loop {
            interval.tick().await;
            scan_processes_once(&app, &state).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_match_known_game_and_exclude_obs_from_activity() {
        let mut procs = HashSet::new();
        procs.insert("obs64.exe".to_string());
        assert_eq!(detect_activity(&procs, 1000), None);

        procs.insert("valorant.exe".to_string());
        let act = detect_activity(&procs, 1000).expect("should detect VALORANT");
        assert_eq!(act.name, "VALORANT");
        assert_eq!(act.activity_type, "playing");
        assert_eq!(act.start_time, 1000);
    }

    #[test]
    fn test_detect_streamer_software_default_and_custom() {
        let mut procs = HashSet::new();
        procs.insert("obs64.exe".to_string());
        procs.insert("mycustomrecorder.exe".to_string());

        let custom = vec!["MyCustomRecorder.exe".to_string()];
        let apps = detect_streamer_apps(&procs, &custom);
        assert_eq!(apps, vec!["OBS Studio", "mycustomrecorder.exe"]);
    }

    #[test]
    fn test_process_name_matching_case_insensitive() {
        let mut procs = HashSet::new();
        procs.insert("spotify.exe".to_string());
        assert!(is_any_process_running(
            &procs,
            &["  Spotify.EXE ".to_string()]
        ));
        assert!(!is_any_process_running(&procs, &["discord.exe".to_string()]));
    }

    #[test]
    fn test_collect_running_process_names_reuses_system() {
        let mut sys = System::new();
        let first = collect_running_process_names_with(&mut sys);
        let second = collect_running_process_names_with(&mut sys);
        assert!(!first.is_empty());
        assert!(!second.is_empty());
    }

    #[test]
    fn test_detect_activity_matches_native_linux_binaries() {
        let mut snap = RunningProcessSnapshot::default();
        snap.record_process("cs2", &["/home/user/.local/share/Steam/steamapps/common/Counter-Strike Global Offensive/game/bin/linuxsteamrt64/cs2".to_string()]);
        let act = detect_activity_from_snapshot(&snap, 42).expect("should detect native Linux cs2");
        assert_eq!(act.name, "Counter-Strike 2");

        let mut snap2 = RunningProcessSnapshot::default();
        snap2.record_process("sober", &["sober".to_string()]);
        assert_eq!(
            detect_activity_from_snapshot(&snap2, 42).map(|a| a.name),
            Some("Roblox".to_string())
        );
    }

    #[test]
    fn test_detect_activity_matches_proton_wine_exe_from_cmdline() {
        // Linux /proc/comm truncates to 15 chars ("Cyberpunk2077.e") or reports "wine64-preloade"
        let mut snap = RunningProcessSnapshot::default();
        snap.record_process(
            "wine64-preloade",
            &[
                "wine64-preloader".to_string(),
                "Z:\\home\\user\\.steam\\steam\\steamapps\\common\\Cyberpunk 2077\\bin\\x64\\Cyberpunk2077.exe".to_string(),
            ],
        );
        let act = detect_activity_from_snapshot(&snap, 99).expect("should detect Proton game");
        assert_eq!(act.name, "Cyberpunk 2077");
    }

    #[test]
    fn test_detect_activity_requires_minecraft_marker_for_java() {
        let mut generic_java = RunningProcessSnapshot::default();
        generic_java.record_process("java", &["java".to_string(), "-jar".to_string(), "my-api.jar".to_string()]);
        assert_eq!(detect_activity_from_snapshot(&generic_java, 10), None);

        let mut mc_java = RunningProcessSnapshot::default();
        mc_java.record_process(
            "java",
            &[
                "/usr/lib/jvm/java-21/bin/java".to_string(),
                "-Xmx4G".to_string(),
                "net.minecraft.client.main.Main".to_string(),
            ],
        );
        let act = detect_activity_from_snapshot(&mc_java, 10).expect("should detect Minecraft Java");
        assert_eq!(act.name, "Minecraft");
        assert_eq!(act.icon_url.as_deref(), Some("/assets/minecraft.webp"));
    }

    #[test]
    fn test_detect_activity_steamapps_common_fallback_ignores_proton_runtime() {
        let mut runtime_only = RunningProcessSnapshot::default();
        runtime_only.record_process(
            "pressure-vessel",
            &["/home/u/.steam/steam/steamapps/common/SteamLinuxRuntime_sniper/run".to_string()],
        );
        runtime_only.record_process(
            "python3",
            &["/home/u/.steam/steam/steamapps/common/Proton - Experimental/proton".to_string()],
        );
        assert_eq!(detect_activity_from_snapshot(&runtime_only, 50), None);

        let mut indie = RunningProcessSnapshot::default();
        indie.record_process(
            "hollow_knight.x",
            &["/home/u/.steam/steam/steamapps/common/Hollow Knight/hollow_knight.x86_64".to_string()],
        );
        let act = detect_activity_from_snapshot(&indie, 50).expect("should detect Steam game folder");
        assert_eq!(act.name, "Hollow Knight");
        assert_eq!(act.activity_type, "playing");
    }
}
