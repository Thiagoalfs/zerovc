use crate::types::{RegisteredGame, UserSettings};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;

const USER_SETTINGS_KEY: &str = "user_settings";
const SERVER_URL_KEY: &str = "server_url";
const MIGRATED_MARKER_KEY: &str = "__migrated_settings_imported";

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("Serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Storage lock poisoned")]
    LockPoisoned,
}

#[derive(Clone)]
pub struct LocalStore {
    conn: Arc<Mutex<Connection>>,
}

impl LocalStore {
    pub fn open(path: &Path) -> Result<Self, StorageError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        Self::from_connection(conn)
    }

    pub fn open_in_memory() -> Result<Self, StorageError> {
        let conn = Connection::open_in_memory()?;
        Self::from_connection(conn)
    }

    fn from_connection(conn: Connection) -> Result<Self, StorageError> {
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS registered_games (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                executable TEXT,
                last_played INTEGER NOT NULL,
                enabled INTEGER NOT NULL DEFAULT 1,
                is_verified INTEGER NOT NULL DEFAULT 0,
                icon_url TEXT
            );

            CREATE TABLE IF NOT EXISTS e2ee_kv (
                namespace TEXT NOT NULL,
                key TEXT NOT NULL,
                value BLOB NOT NULL,
                updated_at INTEGER NOT NULL,
                PRIMARY KEY (namespace, key)
            );
            ",
        )?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Connection>, StorageError> {
        self.conn.lock().map_err(|_| StorageError::LockPoisoned)
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<Value>, StorageError> {
        let conn = self.lock()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?;
        raw.map(|s| serde_json::from_str(&s)).transpose().map_err(Into::into)
    }

    pub fn set_setting(&self, key: &str, value: &Value) -> Result<(), StorageError> {
        let conn = self.lock()?;
        let encoded = serde_json::to_string(value)?;
        conn.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, encoded, now_unix()],
        )?;
        Ok(())
    }

    pub fn delete_setting(&self, key: &str) -> Result<(), StorageError> {
        let conn = self.lock()?;
        conn.execute("DELETE FROM settings WHERE key = ?1", params![key])?;
        Ok(())
    }

    pub fn load_user_settings(&self) -> Result<UserSettings, StorageError> {
        match self.get_setting(USER_SETTINGS_KEY)? {
            Some(val) => Ok(serde_json::from_value(val)?),
            None => Ok(UserSettings::default()),
        }
    }

    pub fn save_user_settings(&self, settings: &UserSettings) -> Result<(), StorageError> {
        let val = serde_json::to_value(settings)?;
        self.set_setting(USER_SETTINGS_KEY, &val)
    }

    pub fn get_server_url(&self) -> Result<Option<String>, StorageError> {
        match self.get_setting(SERVER_URL_KEY)? {
            Some(Value::String(s)) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    Ok(None)
                } else {
                    Ok(Some(trimmed.to_string()))
                }
            }
            _ => Ok(None),
        }
    }

    pub fn set_server_url(&self, url: &str) -> Result<(), StorageError> {
        let trimmed = url.trim();
        if trimmed.is_empty() {
            self.delete_setting(SERVER_URL_KEY)
        } else {
            self.set_setting(SERVER_URL_KEY, &Value::String(trimmed.to_string()))
        }
    }

    pub fn list_games(&self) -> Result<Vec<RegisteredGame>, StorageError> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT id, name, executable, last_played, enabled, is_verified, icon_url
             FROM registered_games
             ORDER BY last_played DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(RegisteredGame {
                id: row.get(0)?,
                name: row.get(1)?,
                executable: row.get(2)?,
                last_played: row.get(3)?,
                enabled: row.get::<_, i64>(4)? != 0,
                is_verified: row.get::<_, i64>(5)? != 0,
                icon_url: row.get(6)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn upsert_game(&self, game: &RegisteredGame) -> Result<(), StorageError> {
        let conn = self.lock()?;
        upsert_game_tx(&conn, game)
    }

    pub fn set_game_enabled(&self, id: &str, enabled: bool) -> Result<(), StorageError> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE registered_games SET enabled = ?2 WHERE id = ?1",
            params![id, i64::from(enabled)],
        )?;
        Ok(())
    }

    pub fn rename_game(&self, id: &str, new_name: &str) -> Result<(), StorageError> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let conn = self.lock()?;
        conn.execute(
            "UPDATE registered_games SET name = ?2 WHERE id = ?1",
            params![id, trimmed],
        )?;
        Ok(())
    }

    pub fn remove_game(&self, id: &str) -> Result<(), StorageError> {
        let conn = self.lock()?;
        conn.execute("DELETE FROM registered_games WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn e2ee_get(&self, namespace: &str, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT value FROM e2ee_kv WHERE namespace = ?1 AND key = ?2",
            params![namespace, key],
            |row| row.get(0),
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn e2ee_set(&self, namespace: &str, key: &str, value: &[u8]) -> Result<(), StorageError> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO e2ee_kv (namespace, key, value, updated_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(namespace, key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![namespace, key, value, now_unix()],
        )?;
        Ok(())
    }

    pub fn e2ee_delete(&self, namespace: &str, key: &str) -> Result<(), StorageError> {
        let conn = self.lock()?;
        conn.execute(
            "DELETE FROM e2ee_kv WHERE namespace = ?1 AND key = ?2",
            params![namespace, key],
        )?;
        Ok(())
    }

    pub fn e2ee_list_keys(&self, namespace: &str) -> Result<Vec<String>, StorageError> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT key FROM e2ee_kv WHERE namespace = ?1 ORDER BY key ASC",
        )?;
        let rows = stmt.query_map(params![namespace], |row| row.get(0))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn e2ee_list_entries(&self, namespace: &str) -> Result<Vec<(String, Vec<u8>)>, StorageError> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT key, value FROM e2ee_kv WHERE namespace = ?1 ORDER BY key ASC",
        )?;
        let rows = stmt.query_map(params![namespace], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn e2ee_clear_namespace(&self, namespace: &str) -> Result<(), StorageError> {
        let conn = self.lock()?;
        conn.execute("DELETE FROM e2ee_kv WHERE namespace = ?1", params![namespace])?;
        Ok(())
    }

    pub fn clear_e2ee_state(&self) -> Result<(), StorageError> {
        let conn = self.lock()?;
        conn.execute("DELETE FROM e2ee_kv", [])?;
        conn.execute("DELETE FROM settings WHERE key = ?1", params!["zerovc_device_id"])?;
        Ok(())
    }

    /// Imports `migrated_settings.json` on first boot (no-op if file does not exist or was already imported).
    /// Returns `Ok(true)` if migration was performed during this call.
    pub fn import_migrated_settings(&self, path: &Path) -> Result<bool, StorageError> {
        if !path.is_file() {
            return Ok(false);
        }
        if matches!(
            self.get_setting(MIGRATED_MARKER_KEY)?,
            Some(Value::Bool(true))
        ) {
            return Ok(false);
        }

        let raw = std::fs::read_to_string(path)?;
        let parsed: Value = serde_json::from_str(&raw)?;
        let Some(obj) = parsed.as_object() else {
            return Ok(false);
        };

        let mut conn = self.lock()?;
        let tx = conn.transaction()?;
        let ts = now_unix();

        let mut merged_user_settings = serde_json::to_value(UserSettings::default())?;
        if let Some(existing_raw) = tx
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![USER_SETTINGS_KEY],
                |row| row.get::<_, String>(0),
            )
            .optional()?
        {
            if let Ok(existing_val) = serde_json::from_str::<Value>(&existing_raw) {
                merged_user_settings = existing_val;
            }
        }

        for (k, v) in obj {
            match k.as_str() {
                "registered_games" | "registeredGames" | "zerovc_registered_games" => {
                    for game in extract_games(v) {
                        upsert_game_tx(&tx, &game)?;
                    }
                }
                "user_settings" | "userSettings" | "settings" => {
                    if let Some(nested) = v.as_object() {
                        if let Some(target) = merged_user_settings.as_object_mut() {
                            for (sk, sv) in nested {
                                target.insert(sk.clone(), sv.clone());
                            }
                        }
                    }
                }
                _ => {
                    let encoded = serde_json::to_string(v)?;
                    tx.execute(
                        "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
                         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                        params![k, encoded, ts],
                    )?;
                    apply_legacy_setting_key(&mut merged_user_settings, k, v);
                }
            }
        }

        // Validate/normalize UserSettings per-field defensively so one bad field never wipes others
        let normalized = normalize_user_settings_defensively(&merged_user_settings)?;
        let user_settings_json = serde_json::to_string(&normalized)?;
        tx.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![USER_SETTINGS_KEY, user_settings_json, ts],
        )?;
        tx.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, 'true', ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![MIGRATED_MARKER_KEY, ts],
        )?;

        tx.commit()?;
        Ok(true)
    }
}

fn upsert_game_tx(conn: &Connection, game: &RegisteredGame) -> Result<(), StorageError> {
    conn.execute(
        "INSERT INTO registered_games (id, name, executable, last_played, enabled, is_verified, icon_url)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(id) DO UPDATE SET
             name = excluded.name,
             executable = excluded.executable,
             last_played = excluded.last_played,
             enabled = excluded.enabled,
             is_verified = excluded.is_verified,
             icon_url = excluded.icon_url",
        params![
            game.id,
            game.name,
            game.executable,
            game.last_played,
            i64::from(game.enabled),
            i64::from(game.is_verified),
            game.icon_url,
        ],
    )?;
    Ok(())
}

fn extract_games(val: &Value) -> Vec<RegisteredGame> {
    let resolved: Value = match val {
        Value::String(s) => serde_json::from_str(s).unwrap_or(Value::Null),
        other => other.clone(),
    };
    if let Some(arr) = resolved.as_array() {
        return arr
            .iter()
            .filter_map(|item| serde_json::from_value::<RegisteredGame>(item.clone()).ok())
            .collect();
    }
    if let Some(games_val) = resolved.pointer("/state/games").and_then(|v| v.as_array()) {
        return games_val
            .iter()
            .filter_map(|item| serde_json::from_value::<RegisteredGame>(item.clone()).ok())
            .collect();
    }
    Vec::new()
}

fn apply_legacy_setting_key(target: &mut Value, key: &str, val: &Value) {
    let Some(map) = target.as_object_mut() else {
        return;
    };
    let mapped = match key {
        "zerovc_theme" => Some("theme"),
        "zerovc_accent_color" => Some("accentColor"),
        "zerovc_chat_density" => Some("chatDensity"),
        "zerovc_ui_zoom" => Some("uiZoom"),
        "zerovc_autoplay_gifs" => Some("autoplayGifs"),
        "zerovc_channellist_width" => Some("channelListWidth"),
        "zerovc_memberlist_width" => Some("memberListWidth"),
        "zerovc_reduced_motion" => Some("reducedMotion"),
        "zerovc_chat_font_size" => Some("chatFontSize"),
        "zerovc_high_contrast" => Some("highContrast"),
        "zerovc_tts_enabled" => Some("textToSpeechEnabled"),
        "zerovc_minimize_to_tray" | "minimizeToTray" => Some("minimizeToTray"),
        "zerovc_auto_start" | "autoStart" => Some("autoStart"),
        "zerovc_hardware_acceleration" | "hardwareAcceleration" => Some("hardwareAcceleration"),
        "zerovc_sounds_enabled" => Some("soundsEnabled"),
        "zerovc_sound_volume" => Some("soundVolume"),
        "zerovc_sound_channel_events" => Some("soundChannelEvents"),
        "zerovc_sound_user_join_leave" => Some("soundUserJoinLeave"),
        "zerovc_sound_stream_events" => Some("soundStreamEvents"),
        "zerovc_sound_mute_events" => Some("soundMuteEvents"),
        "zerovc_sound_message_events" => Some("soundMessageEvents"),
        "zerovc_notifications_desktop" => Some("notificationsDesktop"),
        "zerovc_haptic_feedback" => Some("hapticFeedback"),
        "zerovc_audio_proc_mode" => Some("audioProcessingMode"),
        "zerovc_rnnoise_level" => Some("rnnoiseLevel"),
        "zerovc_vad_auto_sensitivity" => Some("vadAutoSensitivity"),
        "zerovc_vad_sensitivity" => Some("vadSensitivity"),
        "zerovc_vad_hangover" => Some("vadHangover"),
        "zerovc_echo_cancellation" => Some("echoCancellation"),
        "zerovc_noise_suppression" => Some("noiseSuppression"),
        "zerovc_auto_gain_control" => Some("autoGainControl"),
        "zerovc_dm_privacy" => Some("dmPrivacy"),
        "zerovc_input_mode" => Some("inputMode"),
        "zerovc_input_volume" => Some("inputVolume"),
        "zerovc_output_volume" => Some("outputVolume"),
        "zerovc_show_voice_users_bar" => Some("showVoiceUsersInBar"),
        "zerovc_audio_input_device" => Some("audioInputDeviceId"),
        "zerovc_audio_output_device" => Some("audioOutputDeviceId"),
        "splashColors" => Some("splashColors"),
        _ => None,
    };
    if let Some(field) = mapped {
        let coerced = coerce_legacy_value(val, map.get(field));
        map.insert(field.to_string(), coerced);
    }
}

fn normalize_user_settings_defensively(merged: &Value) -> Result<UserSettings, StorageError> {
    let default_val = serde_json::to_value(UserSettings::default())?;
    let mut clean_map = default_val
        .as_object()
        .cloned()
        .unwrap_or_default();

    if let Some(src_map) = merged.as_object() {
        for (k, v) in src_map {
            if !clean_map.contains_key(k) {
                continue;
            }
            let prev = clean_map.get(k).cloned();
            let candidate = coerce_legacy_value(v, prev.as_ref());
            clean_map.insert(k.clone(), candidate);
            if serde_json::from_value::<UserSettings>(Value::Object(clean_map.clone())).is_err() {
                tracing::warn!("Ignoring invalid migrated setting field '{k}'; keeping default");
                if let Some(old_val) = prev {
                    clean_map.insert(k.clone(), old_val);
                }
            }
        }
    }

    Ok(serde_json::from_value(Value::Object(clean_map)).unwrap_or_default())
}

fn coerce_legacy_value(val: &Value, existing: Option<&Value>) -> Value {
    if let (Value::String(s), Some(Value::Bool(_))) = (val, existing) {
        if s == "true" {
            return Value::Bool(true);
        }
        if s == "false" {
            return Value::Bool(false);
        }
    }
    if let (Value::String(s), Some(Value::Number(_))) = (val, existing) {
        if let Ok(n) = s.parse::<u64>() {
            return Value::from(n);
        }
        if let Ok(f) = s.parse::<f64>() {
            if let Some(num) = serde_json::Number::from_f64(f) {
                return Value::Number(num);
            }
        }
    }
    val.clone()
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn unique_temp_dir(label: &str) -> PathBuf {
        let mut rng = [0u8; 8];
        getrandom::getrandom(&mut rng).unwrap();
        let suffix: String = rng.iter().map(|b| format!("{b:02x}")).collect();
        std::env::temp_dir().join(format!("zerovc_sqlite_{label}_{suffix}"))
    }

    #[test]
    fn test_settings_and_games_roundtrip() {
        let store = LocalStore::open_in_memory().unwrap();

        let mut settings = UserSettings::default();
        settings.theme = "oled".to_string();
        settings.ui_zoom = 115.0;
        settings.minimize_to_tray = false;
        store.save_user_settings(&settings).unwrap();

        let loaded = store.load_user_settings().unwrap();
        assert_eq!(loaded, settings);

        store
            .set_setting("custom_flag", &serde_json::json!({"nested": [1, 2, 3]}))
            .unwrap();
        assert_eq!(
            store.get_setting("custom_flag").unwrap(),
            Some(serde_json::json!({"nested": [1, 2, 3]}))
        );

        let game = RegisteredGame {
            id: "game-1".to_string(),
            name: "Minecraft".to_string(),
            executable: Some("javaw.exe".to_string()),
            last_played: 1700000000,
            enabled: true,
            is_verified: true,
            icon_url: Some("https://example.com/mc.png".to_string()),
        };
        store.upsert_game(&game).unwrap();
        store.set_game_enabled("game-1", false).unwrap();
        store.rename_game("game-1", "Minecraft Java").unwrap();

        let games = store.list_games().unwrap();
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].name, "Minecraft Java");
        assert!(!games[0].enabled);

        store.remove_game("game-1").unwrap();
        assert!(store.list_games().unwrap().is_empty());
    }

    #[test]
    fn test_e2ee_kv_namespaced_roundtrip() {
        let store = LocalStore::open_in_memory().unwrap();

        store.e2ee_set("olm_account", "identity", b"secret-blob-1").unwrap();
        store.e2ee_set("megolm_inbound", "identity", b"other-ns-blob").unwrap();
        store.e2ee_set("olm_account", "otk_1", b"otk-bytes").unwrap();

        assert_eq!(
            store.e2ee_get("olm_account", "identity").unwrap().as_deref(),
            Some(b"secret-blob-1".as_slice())
        );
        assert_eq!(
            store.e2ee_get("megolm_inbound", "identity").unwrap().as_deref(),
            Some(b"other-ns-blob".as_slice())
        );
        assert_eq!(
            store.e2ee_list_keys("olm_account").unwrap(),
            vec!["identity".to_string(), "otk_1".to_string()]
        );

        store.e2ee_delete("olm_account", "otk_1").unwrap();
        assert!(store.e2ee_get("olm_account", "otk_1").unwrap().is_none());

        store.e2ee_clear_namespace("olm_account").unwrap();
        assert!(store.e2ee_list_keys("olm_account").unwrap().is_empty());
        assert!(store.e2ee_get("megolm_inbound", "identity").unwrap().is_some());

        store
            .set_setting("zerovc_device_id", &Value::String("dev-1".to_string()))
            .unwrap();
        store.clear_e2ee_state().unwrap();
        assert!(store.e2ee_get("megolm_inbound", "identity").unwrap().is_none());
        assert!(store.get_setting("zerovc_device_id").unwrap().is_none());
    }

    #[test]
    fn test_import_migrated_settings_first_boot() {
        let dir = unique_temp_dir("migrate");
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("zerovc.db");
        let migrated_path = dir.join("migrated_settings.json");

        let payload = serde_json::json!({
            "zerovc_theme": "oled",
            "zerovc_minimize_to_tray": "false",
            "zerovc_sound_volume": "42",
            "zerovc_ui_zoom": "not-a-float",
            "zerovc_sound_channel_events": "false",
            "zerovc_sound_user_join_leave": "false",
            "zerovc_sound_stream_events": "false",
            "zerovc_sound_mute_events": "false",
            "zerovc_sound_message_events": "false",
            "zerovc_haptic_feedback": "false",
            "zerovc_show_voice_users_bar": "false",
            "hardwareAcceleration": false,
            "zerovc_device_id": "dev-abc-123",
            "zerovc_registered_games": {
                "state": {
                    "games": [
                        {
                            "id": "g-1",
                            "name": "Hollow Knight",
                            "executable": "hollow_knight.exe",
                            "lastPlayed": 1700000500,
                            "enabled": true,
                            "isVerified": true,
                            "icon_url": "https://cdn.example.com/hk.png"
                        }
                    ]
                },
                "version": 0
            }
        });
        std::fs::write(&migrated_path, serde_json::to_string_pretty(&payload).unwrap()).unwrap();

        let store = LocalStore::open(&db_path).unwrap();
        assert!(store.import_migrated_settings(&migrated_path).unwrap());
        // Second call must be a no-op
        assert!(!store.import_migrated_settings(&migrated_path).unwrap());

        let settings = store.load_user_settings().unwrap();
        assert_eq!(settings.theme, "oled");
        assert!(!settings.minimize_to_tray);
        assert_eq!(settings.sound_volume, 42);
        // Invalid field falls back to its own default without wiping other migrated fields
        assert_eq!(settings.ui_zoom, 100.0);
        assert!(!settings.sound_channel_events);
        assert!(!settings.sound_user_join_leave);
        assert!(!settings.sound_stream_events);
        assert!(!settings.sound_mute_events);
        assert!(!settings.sound_message_events);
        assert!(!settings.haptic_feedback);
        assert!(!settings.show_voice_users_in_bar);
        assert!(!settings.hardware_acceleration);

        assert_eq!(
            store.get_setting("zerovc_device_id").unwrap(),
            Some(Value::String("dev-abc-123".to_string()))
        );

        let games = store.list_games().unwrap();
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].name, "Hollow Knight");
        assert_eq!(
            games[0].icon_url.as_deref(),
            Some("https://cdn.example.com/hk.png")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_server_url_persistence() {
        let store = LocalStore::open_in_memory().unwrap();
        assert_eq!(store.get_server_url().unwrap(), None);

        store.set_server_url("http://26.10.20.30:8080").unwrap();
        assert_eq!(
            store.get_server_url().unwrap().as_deref(),
            Some("http://26.10.20.30:8080")
        );

        store.set_server_url("  https://zerovc.safiroko.xyz  ").unwrap();
        assert_eq!(
            store.get_server_url().unwrap().as_deref(),
            Some("https://zerovc.safiroko.xyz")
        );

        store.set_server_url("").unwrap();
        assert_eq!(store.get_server_url().unwrap(), None);
    }
}
