#[cfg(not(target_os = "android"))]
use crate::storage::APP_IDENTIFIER;
use base64::Engine;
#[cfg(not(target_os = "android"))]
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
#[cfg(not(target_os = "android"))]
use std::path::PathBuf;
#[cfg(not(target_os = "android"))]
use tokio::io::AsyncWriteExt;
use url::Url;

pub const UPDATER_ENDPOINT: &str =
    "https://github.com/Thiagoalfs/zerovc/releases/latest/download/latest.json";

pub const UPDATER_PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEI3RDcyOUJBRTdDRUE0OUEKUldTYXBNN251aW5YdHp0NVNmY1RWd2thWGxaK2lIa2tJZnlvYlJsTW8yVlJpZVFzbU9sZFoyZFEK";

pub const GITHUB_RELEASE_REPO: &str = "Thiagoalfs/zerovc";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateManifest {
    pub version: String,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub pub_date: Option<String>,
    #[serde(default)]
    pub platforms: HashMap<String, PlatformRelease>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformRelease {
    pub url: String,
    pub signature: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AvailableUpdate {
    pub version: String,
    pub notes: Option<String>,
    pub url: String,
    pub signature: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct UpdateProgress {
    pub percent: f64,
    pub transferred: u64,
    pub total: u64,
    pub installing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SemVer {
    major: u64,
    minor: u64,
    patch: u64,
    pre: Option<String>,
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => a.cmp(b),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn is_valid_semver_tag(tag: &str) -> bool {
    !tag.is_empty()
        && !tag.contains("..")
        && tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        && !tag.split('.').any(str::is_empty)
}

fn parse_semver(version: &str) -> Result<SemVer, String> {
    let trimmed = version.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let (without_build, build) = match stripped.split_once('+') {
        Some((core_pre, b)) => (core_pre, Some(b)),
        None => (stripped, None),
    };
    if let Some(b) = build {
        if !is_valid_semver_tag(b) {
            return Err(format!("Metadados de build semver inválidos em '{version}'"));
        }
    }
    let (core, pre) = match without_build.split_once('-') {
        Some((c, p)) => {
            if !is_valid_semver_tag(p) {
                return Err(format!("Tag prerelease semver inválida em '{version}'"));
            }
            (c, Some(p.to_string()))
        }
        None => (without_build, None),
    };

    let mut parts = core.split('.');
    let (Some(major_str), Some(minor_str), Some(patch_str)) =
        (parts.next(), parts.next(), parts.next())
    else {
        return Err(format!("Versão semver inválida: '{version}'"));
    };
    if parts.next().is_some() {
        return Err(format!("Versão semver inválida: '{version}'"));
    }

    let major = major_str
        .parse::<u64>()
        .map_err(|_| format!("Versão major inválida em '{version}'"))?;
    let minor = minor_str
        .parse::<u64>()
        .map_err(|_| format!("Versão minor inválida em '{version}'"))?;
    let patch = patch_str
        .parse::<u64>()
        .map_err(|_| format!("Versão patch inválida em '{version}'"))?;

    Ok(SemVer {
        major,
        minor,
        patch,
        pre,
    })
}

pub fn compare_semver(lhs: &str, rhs: &str) -> Result<Ordering, String> {
    let a = parse_semver(lhs)?;
    let b = parse_semver(rhs)?;
    Ok(a.cmp(&b))
}

pub fn is_newer_version(current_version: &str, candidate_version: &str) -> Result<bool, String> {
    Ok(compare_semver(candidate_version, current_version)? == Ordering::Greater)
}

/// Returns `true` when `version` parses as semver (with optional leading `v`/`V`)
/// and its major version is `>= 2`.
pub fn is_mandatory_major_upgrade(version: &str) -> bool {
    parse_semver(version)
        .map(|v| v.major >= 2)
        .unwrap_or(false)
}

pub fn current_platform_key() -> Option<&'static str> {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        Some("windows-x86_64")
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        Some("linux-x86_64")
    }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64")
    )))]
    {
        None
    }
}

pub fn check_manifest_for_platform(
    manifest: &UpdateManifest,
    current_version: &str,
    platform_key: &str,
) -> Result<Option<AvailableUpdate>, String> {
    if !is_newer_version(current_version, &manifest.version)? {
        return Ok(None);
    }

    let Some(release) = manifest.platforms.get(platform_key) else {
        return Ok(None);
    };

    let clean_version = manifest
        .version
        .trim()
        .strip_prefix('v')
        .or_else(|| manifest.version.trim().strip_prefix('V'))
        .unwrap_or(manifest.version.trim())
        .to_string();

    Ok(Some(AvailableUpdate {
        version: clean_version,
        notes: manifest.notes.clone(),
        url: release.url.clone(),
        signature: release.signature.clone(),
    }))
}

pub async fn check_for_update(current_version: &str) -> Result<Option<AvailableUpdate>, String> {
    check_for_update_from_url(UPDATER_ENDPOINT, current_version).await
}

pub async fn check_for_update_from_url(
    endpoint: &str,
    current_version: &str,
) -> Result<Option<AvailableUpdate>, String> {
    validate_https_url(endpoint)?;

    let Some(platform_key) = current_platform_key() else {
        return Ok(None);
    };

    let client = reqwest::Client::builder()
        .https_only(true)
        .timeout(std::time::Duration::from_secs(30))
        .user_agent(format!("ZeroVC/{current_version}"))
        .build()
        .map_err(|e| format!("Falha ao inicializar cliente HTTP: {e}"))?;

    let resp = client
        .get(endpoint)
        .send()
        .await
        .map_err(|e| format!("Falha ao consultar atualizações: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("HTTP {} ao consultar {endpoint}", resp.status()));
    }

    let manifest: UpdateManifest = resp
        .json()
        .await
        .map_err(|e| format!("Manifesto latest.json inválido: {e}"))?;

    check_manifest_for_platform(&manifest, current_version, platform_key)
}

pub fn decode_minisign_pubkey(pubkey_b64: &str) -> Result<minisign_verify::PublicKey, String> {
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(pubkey_b64.trim())
        .map_err(|e| format!("Falha ao decodificar chave pública: {e}"))?;
    let text =
        String::from_utf8(decoded).map_err(|e| format!("Chave pública inválida (UTF-8): {e}"))?;
    minisign_verify::PublicKey::decode(&text)
        .map_err(|e| format!("Falha ao interpretar chave pública minisign: {e}"))
}

pub fn verify_minisign_file(
    pkg_path: &Path,
    sig_raw: &str,
    pubkey_b64: &str,
) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(pkg_path)
        .map_err(|e| format!("Falha ao inspecionar pacote para verificação: {e}"))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err("Recusando verificar symlink ou arquivo não regular".to_string());
    }

    let pk = decode_minisign_pubkey(pubkey_b64)?;
    let sig = minisign_verify::Signature::decode(sig_raw).or_else(|_| {
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(sig_raw.trim())
            .map_err(|e| format!("Assinatura inválida: {e}"))?;
        let text = String::from_utf8(decoded)
            .map_err(|e| format!("Assinatura UTF-8 inválida: {e}"))?;
        minisign_verify::Signature::decode(&text)
            .map_err(|e| format!("Assinatura minisign inválida: {e}"))
    })?;

    match pk.verify_stream(&sig) {
        Ok(mut verifier) => {
            let mut file = std::fs::File::open(pkg_path)
                .map_err(|e| format!("Falha ao abrir pacote para verificação: {e}"))?;
            let mut buf = [0u8; 64 * 1024];
            loop {
                let n = file
                    .read(&mut buf)
                    .map_err(|e| format!("Falha ao ler pacote: {e}"))?;
                if n == 0 {
                    break;
                }
                verifier.update(&buf[..n]);
            }
            verifier
                .finalize()
                .map_err(|e| format!("Assinatura do pacote inválida: {e}"))
        }
        Err(minisign_verify::Error::UnsupportedLegacyMode) => {
            let bytes =
                std::fs::read(pkg_path).map_err(|e| format!("Falha ao ler pacote: {e}"))?;
            pk.verify(&bytes, &sig, true)
                .map_err(|e| format!("Assinatura do pacote inválida: {e}"))
        }
        Err(e) => Err(format!("Falha ao inicializar verificação minisign: {e}")),
    }
}

#[cfg(not(target_os = "android"))]
fn default_updates_dir() -> PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(APP_IDENTIFIER)
        .join("updates")
}

#[cfg(not(target_os = "android"))]
fn ensure_secure_updates_dir(updates_dir: &Path) -> Result<(), String> {
    if let Some(parent) = updates_dir.parent() {
        if let Ok(meta) = std::fs::symlink_metadata(parent) {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err("Diretório pai de atualização inválido (symlink)".to_string());
            }
        }
    }

    if let Ok(meta) = std::fs::symlink_metadata(updates_dir) {
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err("Pasta de atualização inválida".to_string());
        }
    }

    std::fs::create_dir_all(updates_dir)
        .map_err(|e| format!("Falha ao preparar pasta de atualização: {e}"))?;

    let meta = std::fs::symlink_metadata(updates_dir)
        .map_err(|e| format!("Falha ao inspecionar pasta de atualização: {e}"))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err("Pasta de atualização inválida".to_string());
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(updates_dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("Falha ao restringir permissões da pasta de atualização: {e}"))?;
    }

    Ok(())
}

fn validate_https_url(raw: &str) -> Result<(), String> {
    let parsed = Url::parse(raw).map_err(|e| format!("URL de atualização inválida: {e}"))?;
    if parsed.scheme() != "https" || parsed.host_str().is_none() {
        return Err(format!("URL de atualização não usa HTTPS válido: {raw}"));
    }
    Ok(())
}

#[cfg(not(target_os = "android"))]
fn prepare_clean_dest_file(dest_path: &Path) -> Result<(), String> {
    if let Ok(meta) = std::fs::symlink_metadata(dest_path) {
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err("Destino de download inválido (symlink ou diretório)".to_string());
        }
        std::fs::remove_file(dest_path)
            .map_err(|e| format!("Falha ao remover arquivo anterior: {e}"))?;
    }
    Ok(())
}

#[cfg(not(target_os = "android"))]
async fn stream_response_to_file<F>(
    resp: reqwest::Response,
    url: &str,
    dest_path: &Path,
    progress_cb: &mut F,
) -> Result<u64, String>
where
    F: FnMut(UpdateProgress) + Send,
{
    let total = resp.content_length().unwrap_or(0);
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dest_path)
        .await
        .map_err(|e| format!("Falha ao criar arquivo de destino: {e}"))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dest_path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("Falha ao proteger arquivo baixado: {e}"))?;
    }

    let mut transferred: u64 = 0;
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let data = chunk.map_err(|e| format!("Erro durante download de {url}: {e}"))?;
        file.write_all(&data)
            .await
            .map_err(|e| format!("Falha ao gravar arquivo baixado: {e}"))?;
        transferred += data.len() as u64;
        let percent = if total > 0 {
            ((transferred as f64 / total as f64) * 100.0).min(100.0)
        } else {
            0.0
        };
        progress_cb(UpdateProgress {
            percent,
            transferred,
            total,
            installing: false,
        });
    }

    file.flush()
        .await
        .map_err(|e| format!("Falha ao finalizar arquivo baixado: {e}"))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dest_path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("Falha ao proteger arquivo baixado: {e}"))?;
    }

    Ok(transferred)
}

#[cfg(not(target_os = "android"))]
async fn download_file_to<F>(
    url: &str,
    dest_path: &Path,
    mut progress_cb: F,
) -> Result<u64, String>
where
    F: FnMut(UpdateProgress) + Send,
{
    validate_https_url(url)?;

    let client = reqwest::Client::builder()
        .https_only(true)
        .timeout(std::time::Duration::from_secs(300))
        .build()
        .map_err(|e| format!("Falha ao inicializar cliente HTTP: {e}"))?;

    let mut last_err = String::new();
    for attempt in 0..3 {
        prepare_clean_dest_file(dest_path)?;

        match client.get(url).send().await {
            Ok(resp) if resp.status().is_success() => {
                match stream_response_to_file(resp, url, dest_path, &mut progress_cb).await {
                    Ok(transferred) => return Ok(transferred),
                    Err(e) => {
                        let _ = tokio::fs::remove_file(dest_path).await;
                        last_err = e;
                    }
                }
            }
            Ok(resp) => {
                last_err = format!("HTTP {} ao baixar {url}", resp.status());
            }
            Err(e) => {
                last_err = format!("Falha de rede ao baixar {url}: {e}");
            }
        }
        if attempt < 2 {
            tokio::time::sleep(std::time::Duration::from_millis(500 * (attempt as u64 + 1)))
                .await;
        }
    }

    let _ = tokio::fs::remove_file(dest_path).await;
    Err(last_err)
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy)]
enum LinuxPkgKind {
    Deb,
    Rpm,
    Pacman,
}

#[cfg(target_os = "linux")]
fn command_exists(bin: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join(bin).is_file()))
        .unwrap_or(false)
}

#[cfg(target_os = "linux")]
fn detect_linux_pkg_kind() -> Option<LinuxPkgKind> {
    let os_release = std::fs::read_to_string("/etc/os-release")
        .unwrap_or_default()
        .to_lowercase();

    if (os_release.contains("arch")
        || os_release.contains("manjaro")
        || os_release.contains("endeavouros")
        || os_release.contains("cachyos")
        || os_release.contains("garuda")
        || Path::new("/etc/arch-release").exists())
        && command_exists("pacman")
    {
        return Some(LinuxPkgKind::Pacman);
    }

    if (os_release.contains("fedora")
        || os_release.contains("rhel")
        || os_release.contains("centos")
        || os_release.contains("rocky")
        || os_release.contains("alma")
        || os_release.contains("suse"))
        && (command_exists("dnf") || command_exists("zypper") || command_exists("rpm"))
    {
        return Some(LinuxPkgKind::Rpm);
    }

    if (os_release.contains("ubuntu")
        || os_release.contains("debian")
        || os_release.contains("mint")
        || os_release.contains("pop"))
        && (command_exists("apt-get") || command_exists("dpkg"))
    {
        return Some(LinuxPkgKind::Deb);
    }

    if command_exists("apt-get") || command_exists("dpkg") {
        Some(LinuxPkgKind::Deb)
    } else if command_exists("dnf") || command_exists("zypper") || command_exists("rpm") {
        Some(LinuxPkgKind::Rpm)
    } else if command_exists("pacman") {
        Some(LinuxPkgKind::Pacman)
    } else {
        None
    }
}

#[cfg(target_os = "linux")]
async fn download_and_install_linux_package<F>(
    version: &str,
    updates_dir: &Path,
    mut progress_cb: F,
) -> Result<(), String>
where
    F: FnMut(UpdateProgress) + Send,
{
    let Some(pkg_kind) = detect_linux_pkg_kind() else {
        return Err("linux-package-manual-update".to_string());
    };

    if !command_exists("pkexec") {
        return Err("linux-package-manual-update".to_string());
    }

    let file_name = match pkg_kind {
        LinuxPkgKind::Deb => "ZeroVC.deb",
        LinuxPkgKind::Rpm => "ZeroVC.rpm",
        LinuxPkgKind::Pacman => "ZeroVC.pacman",
    };

    let tag = if version.starts_with('v') {
        version.to_string()
    } else {
        format!("v{version}")
    };
    let download_url =
        format!("https://github.com/{GITHUB_RELEASE_REPO}/releases/download/{tag}/{file_name}");
    let sig_url = format!("{download_url}.sig");

    let dest_path = updates_dir.join(file_name);
    let sig_path = updates_dir.join(format!("{file_name}.sig"));

    progress_cb(UpdateProgress {
        percent: 5.0,
        transferred: 0,
        total: 0,
        installing: false,
    });

    let total_bytes = match download_file_to(&download_url, &dest_path, &mut progress_cb).await {
        Ok(bytes) => bytes,
        Err(err) => {
            let _ = tokio::fs::remove_file(&dest_path).await;
            return Err(format!("Falha ao baixar {file_name} ({tag}): {err}"));
        }
    };

    if let Err(err) = download_file_to(&sig_url, &sig_path, |_| {}).await {
        let _ = tokio::fs::remove_file(&dest_path).await;
        let _ = tokio::fs::remove_file(&sig_path).await;
        return Err(format!(
            "Falha ao baixar assinatura {file_name}.sig ({tag}): {err}"
        ));
    }

    let sig_raw = match tokio::fs::read_to_string(&sig_path).await {
        Ok(s) => s,
        Err(e) => {
            let _ = tokio::fs::remove_file(&dest_path).await;
            let _ = tokio::fs::remove_file(&sig_path).await;
            return Err(format!("Falha ao ler assinatura: {e}"));
        }
    };

    if let Err(err) = verify_minisign_file(&dest_path, &sig_raw, UPDATER_PUBKEY) {
        let _ = tokio::fs::remove_file(&dest_path).await;
        let _ = tokio::fs::remove_file(&sig_path).await;
        return Err(err);
    }

    progress_cb(UpdateProgress {
        percent: 100.0,
        transferred: total_bytes.max(1),
        total: total_bytes.max(1),
        installing: true,
    });

    let dest_str = dest_path.to_string_lossy().to_string();
    let mut cmd = tokio::process::Command::new("pkexec");
    match pkg_kind {
        LinuxPkgKind::Deb => {
            if command_exists("apt-get") {
                cmd.args(["apt-get", "install", "-y", &dest_str]);
            } else {
                cmd.args(["dpkg", "-i", &dest_str]);
            }
        }
        LinuxPkgKind::Rpm => {
            if command_exists("dnf") {
                cmd.args(["dnf", "install", "-y", &dest_str]);
            } else if command_exists("zypper") {
                cmd.args(["zypper", "--non-interactive", "install", &dest_str]);
            } else {
                cmd.args(["rpm", "-Uvh", "--replacepkgs", &dest_str]);
            }
        }
        LinuxPkgKind::Pacman => {
            cmd.args(["pacman", "-U", "--noconfirm", &dest_str]);
        }
    }

    let install_out = cmd
        .output()
        .await
        .map_err(|e| format!("Falha ao iniciar instalador do sistema: {e}"))?;
    let _ = tokio::fs::remove_file(&dest_path).await;
    let _ = tokio::fs::remove_file(&sig_path).await;

    if !install_out.status.success() {
        let code = install_out.status.code().unwrap_or(-1);
        if code == 126 || code == 127 {
            return Err("update-auth-cancelled".to_string());
        }
        let stderr = String::from_utf8_lossy(&install_out.stderr);
        return Err(format!(
            "Falha ao instalar {file_name}: {}",
            stderr.trim()
        ));
    }

    Ok(())
}

#[cfg(target_os = "linux")]
fn replace_appimage(downloaded_path: &Path, target_path: &Path) -> Result<(), String> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    if let Ok(meta) = std::fs::symlink_metadata(target_path) {
        if meta.file_type().is_symlink() {
            return Err("Caminho APPIMAGE aponta para um symlink; atualização abortada".to_string());
        }
    }

    std::fs::set_permissions(downloaded_path, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("Falha ao marcar AppImage como executável: {e}"))?;

    if std::fs::rename(downloaded_path, target_path).is_ok() {
        return Ok(());
    }

    let parent = target_path
        .parent()
        .ok_or_else(|| "Caminho APPIMAGE sem diretório pai".to_string())?;
    let staged = parent.join(format!(".zerovc-update-{}.AppImage", std::process::id()));
    prepare_clean_dest_file(&staged)?;
    let mut src = std::fs::File::open(downloaded_path)
        .map_err(|e| format!("Falha ao abrir AppImage baixado: {e}"))?;
    let mut dst = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o755)
        .open(&staged)
        .map_err(|e| format!("Falha ao criar AppImage temporário: {e}"))?;
    if let Err(e) = std::io::copy(&mut src, &mut dst) {
        drop(dst);
        let _ = std::fs::remove_file(&staged);
        return Err(format!("Falha ao copiar AppImage atualizado: {e}"));
    }
    if let Err(e) = dst.sync_all() {
        drop(dst);
        let _ = std::fs::remove_file(&staged);
        return Err(format!("Falha ao sincronizar AppImage atualizado: {e}"));
    }
    drop(dst);
    std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755)).map_err(|e| {
        let _ = std::fs::remove_file(&staged);
        format!("Falha ao definir permissões do AppImage: {e}")
    })?;
    let _ = std::fs::remove_file(downloaded_path);
    std::fs::rename(&staged, target_path).map_err(|e| {
        let _ = std::fs::remove_file(&staged);
        format!("Falha ao substituir AppImage: {e}")
    })
}

pub async fn download_and_apply_update<F>(
    update: &AvailableUpdate,
    mut progress_cb: F,
) -> Result<(), String>
where
    F: FnMut(UpdateProgress) + Send,
{
    #[cfg(not(target_os = "android"))]
    {
        let updates_dir = default_updates_dir();
        ensure_secure_updates_dir(&updates_dir)?;

        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const DETACHED_PROCESS: u32 = 0x0000_0008;
            const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

            let dest_path = updates_dir.join("ZeroVC-Setup.exe");
            let total_bytes = download_file_to(&update.url, &dest_path, &mut progress_cb).await?;

            if let Err(err) = verify_minisign_file(&dest_path, &update.signature, UPDATER_PUBKEY) {
                let _ = tokio::fs::remove_file(&dest_path).await;
                return Err(err);
            }

            progress_cb(UpdateProgress {
                percent: 100.0,
                transferred: total_bytes.max(1),
                total: total_bytes.max(1),
                installing: true,
            });

            std::process::Command::new(&dest_path)
                .arg("/S")
                .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .map_err(|e| format!("Falha ao iniciar ZeroVC-Setup.exe: {e}"))?;

            return Ok(());
        }

        #[cfg(target_os = "linux")]
        {
            if let Some(appimage_os) = std::env::var_os("APPIMAGE") {
                let appimage_path = PathBuf::from(appimage_os);
                let dest_path = updates_dir.join("ZeroVC.AppImage.download");
                let total_bytes =
                    download_file_to(&update.url, &dest_path, &mut progress_cb).await?;

                if let Err(err) =
                    verify_minisign_file(&dest_path, &update.signature, UPDATER_PUBKEY)
                {
                    let _ = tokio::fs::remove_file(&dest_path).await;
                    return Err(err);
                }

                progress_cb(UpdateProgress {
                    percent: 100.0,
                    transferred: total_bytes.max(1),
                    total: total_bytes.max(1),
                    installing: true,
                });

                if let Err(err) = replace_appimage(&dest_path, &appimage_path) {
                    let _ = tokio::fs::remove_file(&dest_path).await;
                    return Err(err);
                }

                return Ok(());
            }

            return download_and_install_linux_package(&update.version, &updates_dir, progress_cb)
                .await;
        }

        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        {
            let _ = (&update, &mut progress_cb);
            Err("Auto-atualização nativa suportada apenas em Windows e Linux".to_string())
        }
    }

    #[cfg(target_os = "android")]
    {
        let _ = (&update, &mut progress_cb);
        Err("Auto-atualização nativa não suportada no Android".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_updater_pubkey_is_valid_minisign() {
        assert!(decode_minisign_pubkey(UPDATER_PUBKEY).is_ok());
    }

    #[test]
    fn test_semver_comparison() {
        assert_eq!(compare_semver("2.0.1", "2.0.0").unwrap(), Ordering::Greater);
        assert_eq!(compare_semver("2.0.0", "2.0.0").unwrap(), Ordering::Equal);
        assert_eq!(compare_semver("2.0.0", "2.0.1").unwrap(), Ordering::Less);
        assert_eq!(compare_semver("v2.1.0", "2.0.9").unwrap(), Ordering::Greater);
        assert_eq!(
            compare_semver("2.0.0-beta.1", "2.0.0").unwrap(),
            Ordering::Less
        );

        assert!(is_newer_version("2.0.0", "2.0.1").unwrap());
        assert!(!is_newer_version("2.0.0", "2.0.0").unwrap());
        assert!(!is_newer_version("2.0.1", "2.0.0").unwrap());
        assert!(is_newer_version("1.1.17", "2.0.0").unwrap());
        assert!(is_newer_version("2.0.0", "v2.0.1").unwrap());
        assert!(is_newer_version("invalid", "2.0.0").is_err());
    }

    #[test]
    fn test_is_mandatory_major_upgrade() {
        assert!(is_mandatory_major_upgrade("2.0.0"));
        assert!(is_mandatory_major_upgrade("v2.1.0"));
        assert!(is_mandatory_major_upgrade("v2.0.0-beta.1"));
        assert!(is_mandatory_major_upgrade("3.4.5"));
        assert!(!is_mandatory_major_upgrade("1.1.17"));
        assert!(!is_mandatory_major_upgrade("v1.9.9"));
        assert!(!is_mandatory_major_upgrade("invalid"));
        assert!(!is_mandatory_major_upgrade(""));
    }

    #[test]
    fn test_check_manifest_for_platform() {
        let json = r#"{
            "version": "v2.0.1",
            "notes": "Fix audio",
            "platforms": {
                "windows-x86_64": {
                    "url": "https://github.com/Thiagoalfs/zerovc/releases/download/v2.0.1/ZeroVC-Setup.exe",
                    "signature": "sig-win"
                },
                "linux-x86_64": {
                    "url": "https://github.com/Thiagoalfs/zerovc/releases/download/v2.0.1/ZeroVC.AppImage",
                    "signature": "sig-linux"
                }
            }
        }"#;
        let manifest: UpdateManifest = serde_json::from_str(json).unwrap();

        let win = check_manifest_for_platform(&manifest, "2.0.0", "windows-x86_64")
            .unwrap()
            .expect("should have windows update");
        assert_eq!(win.version, "2.0.1");
        assert_eq!(win.notes.as_deref(), Some("Fix audio"));
        assert_eq!(win.signature, "sig-win");

        let linux = check_manifest_for_platform(&manifest, "2.0.0", "linux-x86_64")
            .unwrap()
            .expect("should have linux update");
        assert_eq!(linux.signature, "sig-linux");

        assert!(
            check_manifest_for_platform(&manifest, "2.0.1", "windows-x86_64")
                .unwrap()
                .is_none()
        );
        assert!(
            check_manifest_for_platform(&manifest, "2.0.0", "macos-aarch64")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn test_verify_minisign_file_accepts_valid_and_rejects_tampered() {
        let pubkey_text = "untrusted comment: minisign public key E7620F1842B4E81F\nRWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3";
        let pubkey_b64 = base64::engine::general_purpose::STANDARD.encode(pubkey_text);
        let sig_text = "untrusted comment: signature from minisign secret key\nRWQf6LRCGA9i59SLOFxz6NxvASXDJeRtuZykwQepbDEGt87ig1BNpWaVWuNrm73YiIiJbq71Wi+dP9eKL8OC351vwIasSSbXxwA=\ntrusted comment: timestamp:1555779966\tfile:test\nQtKMXWyYcwdpZAlPF7tE2ENJkRd1ujvKjlj1m9RtHTBnZPa5WKU5uWRs5GoP5M/VqE81QFuMKI5k/SfNQUaOAA==";
        let sig_b64 = base64::engine::general_purpose::STANDARD.encode(sig_text);

        let dir = std::env::temp_dir().join(format!(
            "zerovc-core-updater-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let pkg = dir.join("pkg.deb");

        std::fs::write(&pkg, b"test").unwrap();
        assert!(verify_minisign_file(&pkg, sig_text, &pubkey_b64).is_ok());
        assert!(verify_minisign_file(&pkg, &sig_b64, &pubkey_b64).is_ok());

        // Tampered payload must fail
        std::fs::write(&pkg, b"tampered").unwrap();
        assert!(verify_minisign_file(&pkg, sig_text, &pubkey_b64).is_err());

        // Wrong pubkey from production must also fail
        std::fs::write(&pkg, b"test").unwrap();
        assert!(verify_minisign_file(&pkg, sig_text, UPDATER_PUBKEY).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_validate_https_url_rejects_http_and_invalid() {
        assert!(validate_https_url(UPDATER_ENDPOINT).is_ok());
        assert!(validate_https_url("https://example.com/release.exe").is_ok());

        assert!(validate_https_url("http://example.com/latest.json").is_err());
        assert!(validate_https_url("http://github.com/Thiagoalfs/zerovc/latest.json").is_err());
        assert!(validate_https_url("ftp://example.com/file").is_err());
        assert!(validate_https_url("file:///tmp/latest.json").is_err());
        assert!(validate_https_url("https://").is_err());
        assert!(validate_https_url("").is_err());
    }

    #[tokio::test]
    async fn test_check_for_update_from_url_rejects_http() {
        let res = check_for_update_from_url("http://example.com/latest.json", "2.0.0").await;
        assert!(res.is_err());
    }

    #[test]
    fn test_prerelease_path_injection_rejected() {
        // Valid prereleases still parse
        assert!(parse_semver("2.0.1-beta.1").is_ok());
        assert!(parse_semver("v2.0.1-rc-1").is_ok());
        assert!(parse_semver("2.0.1-alpha.1+build.42").is_ok());

        // Path traversal / query / fragment / whitespace injection must fail
        for malicious in [
            "2.0.1-beta/../../evil",
            "2.0.1-..",
            "2.0.1-a..b",
            "2.0.1-.beta",
            "2.0.1-beta.",
            "2.0.1-beta?x=1",
            "2.0.1-beta#frag",
            "2.0.1-beta 1",
            "2.0.1-beta\\evil",
            "2.0.1+../../evil",
            "2.0.1+build?x=1",
        ] {
            assert!(
                parse_semver(malicious).is_err(),
                "expected '{malicious}' to be rejected"
            );
            let manifest = UpdateManifest {
                version: malicious.to_string(),
                notes: None,
                pub_date: None,
                platforms: HashMap::new(),
            };
            assert!(
                check_manifest_for_platform(&manifest, "2.0.0", "linux-x86_64").is_err(),
                "expected manifest version '{malicious}' to be rejected"
            );
        }
    }

    #[test]
    fn test_symlink_rejection() {
        let dir = std::env::temp_dir().join(format!(
            "zerovc-core-symlink-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let real_file = dir.join("real.bin");
        std::fs::write(&real_file, b"hello").unwrap();

        let link_file = dir.join("link.bin");
        let link_dir = dir.join("link_dir");

        #[cfg(unix)]
        let file_link_res = std::os::unix::fs::symlink(&real_file, &link_file);
        #[cfg(windows)]
        let file_link_res = std::os::windows::fs::symlink_file(&real_file, &link_file);

        #[cfg(unix)]
        let dir_link_res = std::os::unix::fs::symlink(&dir, &link_dir);
        #[cfg(windows)]
        let dir_link_res = std::os::windows::fs::symlink_dir(&dir, &link_dir);

        if file_link_res.is_ok() {
            assert!(prepare_clean_dest_file(&link_file).is_err());
            assert!(verify_minisign_file(&link_file, "sig", UPDATER_PUBKEY).is_err());
        } else {
            // Even without symlink privileges on Windows, non-regular file (directory) must be rejected
            let subdir = dir.join("subdir");
            std::fs::create_dir_all(&subdir).unwrap();
            assert!(prepare_clean_dest_file(&subdir).is_err());
            assert!(verify_minisign_file(&subdir, "sig", UPDATER_PUBKEY).is_err());
        }

        if dir_link_res.is_ok() {
            assert!(ensure_secure_updates_dir(&link_dir).is_err());
            assert!(ensure_secure_updates_dir(&link_dir.join("child")).is_err());
        } else {
            // Regular file where updates directory should be must be rejected
            assert!(ensure_secure_updates_dir(&real_file).is_err());
            assert!(ensure_secure_updates_dir(&real_file.join("child")).is_err());
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
