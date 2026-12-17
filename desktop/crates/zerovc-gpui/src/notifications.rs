/// Sends a native OS desktop notification asynchronously without blocking the UI thread.
pub fn send_desktop_notification(title: &str, body: &str) {
    let title = title.to_string();
    let body = body.to_string();
    if title.trim().is_empty() && body.trim().is_empty() {
        return;
    }

    let _ = std::thread::Builder::new()
        .name("zerovc-desktop-notify".to_string())
        .spawn(move || {
            send_desktop_notification_blocking(&title, &body);
        });
}

#[cfg(target_os = "linux")]
fn send_desktop_notification_blocking(title: &str, body: &str) {
    let _ = std::process::Command::new("notify-send")
        .arg("--app-name=ZeroVC")
        .arg("--")
        .arg(title)
        .arg(body)
        .status();
}

#[cfg(target_os = "windows")]
fn send_desktop_notification_blocking(title: &str, body: &str) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // shortcut: uses PowerShell WinRT toast instead of adding a WinRT/COM notification crate; upgrade if custom action buttons are needed.
    const SCRIPT: &str = r#"
$ErrorActionPreference = 'SilentlyContinue'
$t = [System.Security.SecurityElement]::Escape($env:ZEROVC_NOTIFY_TITLE)
$b = [System.Security.SecurityElement]::Escape($env:ZEROVC_NOTIFY_BODY)
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null
$xml = New-Object Windows.Data.Xml.Dom.XmlDocument
$xml.LoadXml("<toast><visual><binding template='ToastText02'><text id='1'>$t</text><text id='2'>$b</text></binding></visual></toast>")
$toast = New-Object Windows.UI.Notifications.ToastNotification $xml
[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('ZeroVC').Show($toast)
"#;

    let _ = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", SCRIPT])
        .env("ZEROVC_NOTIFY_TITLE", title)
        .env("ZEROVC_NOTIFY_BODY", body)
        .creation_flags(CREATE_NO_WINDOW)
        .status();
}

#[cfg(target_os = "macos")]
fn send_desktop_notification_blocking(title: &str, body: &str) {
    let _ = std::process::Command::new("osascript")
        .args([
            "-e",
            "on run argv",
            "-e",
            "display notification (item 2 of argv) with title (item 1 of argv)",
            "-e",
            "end run",
            "--",
            title,
            body,
        ])
        .status();
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
fn send_desktop_notification_blocking(_title: &str, _body: &str) {}
