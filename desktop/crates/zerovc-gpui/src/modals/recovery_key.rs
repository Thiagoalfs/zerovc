use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    div, px, rgb, rgba, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, Render,
    StatefulInteractiveElement, Styled, Subscription, Task, Window,
};
use serde_json::Value;
use tokio::task::AbortHandle;
use zeroize::{Zeroize, Zeroizing};
use zerovc_core::api::E2eeBackupPayload;
use zerovc_core::crypto::backup::{
    decrypt_backup_with_recovery_key, encrypt_backup_with_recovery_key, merge_backup_sessions,
    BackupSessionItem,
};
use zerovc_core::crypto::recovery::{
    generate_recovery_key, parse_recovery_key, RecoveryKeyData, DEFAULT_BACKUP_SALT,
};

use crate::bridge::AppBridge;
use crate::theme::{
    handle_text_input_key_with_clipboard, pill_badge, svg_icon, svg_icon_button, ThemePalette,
    DND_RED, IDLE_YELLOW, SPEAKING_GREEN,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryMode {
    Generate,
    Restore,
}

#[derive(Debug, Clone, Default)]
struct CloudBackupStatus {
    checked: bool,
    exists: bool,
    key_count: usize,
}

pub struct RecoveryKeyModal {
    bridge: Entity<AppBridge>,
    modal_focus: FocusHandle,
    mode: RecoveryMode,
    generated_key: Option<RecoveryKeyData>,
    confirmed_safekeeping: bool,
    copied: bool,
    restore_input: Zeroizing<String>,
    restore_focus: FocusHandle,
    is_busy: bool,
    error_message: Option<String>,
    success_message: Option<String>,
    backup_status: CloudBackupStatus,
    status_task: Option<Task<()>>,
    status_abort: Option<AbortHandle>,
    action_task: Option<Task<()>>,
    action_abort: Option<AbortHandle>,
    save_task: Option<Task<()>>,
    _sub: Subscription,
}

impl Drop for RecoveryKeyModal {
    fn drop(&mut self) {
        self.abort_tasks();
        self.clear_secrets();
    }
}

impl Focusable for RecoveryKeyModal {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.modal_focus.clone()
    }
}

impl RecoveryKeyModal {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let (generated_key, init_err) = match generate_recovery_key() {
            Ok(data) => (Some(data), None),
            Err(err) => (None, Some(format!("Falha ao gerar chave: {err}"))),
        };

        let (core, rt) = {
            let b = bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };

        let status_task = rt.spawn(async move { core.api().e2ee_get_backup().await });
        let status_abort = status_task.abort_handle();
        let status_gpui_task = cx.spawn(async move |this, cx| {
            let res = status_task.await;
            let _ = this.update(cx, |modal, cx| {
                modal.status_abort = None;
                let mut status = CloudBackupStatus {
                    checked: true,
                    exists: false,
                    key_count: 0,
                };
                if let Ok(Ok(val)) = res {
                    if let Some((ct, iv, _, count)) = Self::extract_backup_envelope(&val) {
                        if !ct.is_empty() && !iv.is_empty() {
                            status.exists = true;
                            status.key_count = count;
                        }
                    }
                }
                modal.backup_status = status;
                cx.notify();
            });
        });

        let sub = cx.observe(&bridge, |_, _, cx| cx.notify());

        Self {
            bridge,
            modal_focus: cx.focus_handle(),
            mode: RecoveryMode::Generate,
            generated_key,
            confirmed_safekeeping: false,
            copied: false,
            restore_input: Zeroizing::new(String::new()),
            restore_focus: cx.focus_handle(),
            is_busy: false,
            error_message: init_err,
            success_message: None,
            backup_status: CloudBackupStatus::default(),
            status_task: Some(status_gpui_task),
            status_abort: Some(status_abort),
            action_task: None,
            action_abort: None,
            save_task: None,
            _sub: sub,
        }
    }

    fn clear_secrets(&mut self) {
        self.restore_input.zeroize();
        if let Some(mut key) = self.generated_key.take() {
            key.recovery_key.zeroize();
        }
        self.confirmed_safekeeping = false;
        self.copied = false;
    }

    fn abort_tasks(&mut self) {
        if let Some(h) = self.status_abort.take() {
            h.abort();
        }
        if let Some(h) = self.action_abort.take() {
            h.abort();
        }
        self.status_task = None;
        self.action_task = None;
        self.save_task = None;
    }

    fn extract_backup_envelope(val: &Value) -> Option<(String, String, String, usize)> {
        let backup = val.get("backup").unwrap_or(val);
        let ciphertext = backup
            .get("ciphertext")
            .or_else(|| backup.get("backup_ciphertext"))
            .or_else(|| val.get("ciphertext"))
            .or_else(|| val.get("backup_ciphertext"))
            .and_then(Value::as_str)?
            .to_string();
        let iv = backup
            .get("iv")
            .or_else(|| val.get("iv"))
            .and_then(Value::as_str)?
            .to_string();
        let salt = backup
            .get("salt")
            .or_else(|| val.get("salt"))
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_BACKUP_SALT)
            .to_string();
        let key_count = backup
            .get("key_count")
            .or_else(|| val.get("key_count"))
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;
        Some((ciphertext, iv, salt, key_count))
    }

    fn regenerate_key(&mut self, cx: &mut Context<Self>) {
        self.error_message = None;
        self.success_message = None;
        self.copied = false;
        self.confirmed_safekeeping = false;
        match generate_recovery_key() {
            Ok(data) => self.generated_key = Some(data),
            Err(err) => self.error_message = Some(format!("Falha ao gerar chave: {err}")),
        }
        cx.notify();
    }

    fn copy_generated_key(&mut self, cx: &mut Context<Self>) {
        let Some(ref key_data) = self.generated_key else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(key_data.recovery_key.clone()));
        self.copied = true;
        self.error_message = None;
        cx.notify();
    }

    fn save_generated_key_txt(&mut self, cx: &mut Context<Self>) {
        let Some(ref key_data) = self.generated_key else {
            self.error_message = Some("Gere uma chave de recuperação primeiro.".to_string());
            cx.notify();
            return;
        };
        let content = Zeroizing::new(format!(
            "ZeroVC - Chave de Recuperação E2EE\n\n{}\n\nGuarde este arquivo em um local seguro.\n",
            key_data.recovery_key
        ));
        let start_dir = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .map(|home| {
                let dl = home.join("Downloads");
                if dl.is_dir() {
                    dl
                } else {
                    home
                }
            })
            .unwrap_or_else(|| PathBuf::from("."));

        let rx = cx.prompt_for_new_path(&start_dir, Some("zerovc-recovery-key.txt"));
        let rt = self.bridge.read(cx).rt.clone();
        self.save_task = Some(cx.spawn(async move |this, cx| {
            match rx.await {
                Ok(Ok(Some(path))) => {
                    let write_path = path.clone();
                    let write_res = rt
                        .spawn(async move {
                            tokio::task::spawn_blocking(move || {
                                std::fs::write(&write_path, content.as_bytes())
                                    .map_err(|e| format!("Falha ao salvar arquivo: {e}"))
                            })
                            .await
                            .map_err(|e| format!("Erro interno: {e}"))?
                        })
                        .await;
                    let _ = this.update(cx, |modal, cx| {
                        modal.save_task = None;
                        match write_res {
                            Ok(Ok(())) => {
                                modal.error_message = None;
                                modal.success_message =
                                    Some(format!("Chave salva em {}", path.display()));
                            }
                            Ok(Err(err)) => modal.error_message = Some(err),
                            Err(err) => modal.error_message = Some(err.to_string()),
                        }
                        cx.notify();
                    });
                }
                Ok(Ok(None)) => {
                    let _ = this.update(cx, |modal, _| {
                        modal.save_task = None;
                    });
                }
                Ok(Err(err)) => {
                    let _ = this.update(cx, |modal, cx| {
                        modal.save_task = None;
                        modal.error_message =
                            Some(format!("Falha ao abrir diálogo de salvamento: {err}"));
                        cx.notify();
                    });
                }
                Err(_) => {
                    let _ = this.update(cx, |modal, _| {
                        modal.save_task = None;
                    });
                }
            }
        }));
    }

    fn paste_restore_key(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                self.restore_input = Zeroizing::new(trimmed.to_string());
                self.error_message = None;
                cx.notify();
            }
        }
    }

    fn create_cloud_backup(&mut self, cx: &mut Context<Self>) {
        if self.is_busy {
            return;
        }
        let Some(ref key_data) = self.generated_key else {
            self.error_message = Some("Gere uma chave de recuperação primeiro.".to_string());
            cx.notify();
            return;
        };
        if !self.confirmed_safekeeping {
            self.error_message = Some(
                "Confirme que você salvou sua chave de recuperação em um local seguro."
                    .to_string(),
            );
            cx.notify();
            return;
        }

        let recovery_key = Zeroizing::new(key_data.recovery_key.clone());
        self.is_busy = true;
        self.error_message = None;
        self.success_message = None;
        cx.notify();

        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };

        let task = rt.spawn(async move {
            // Collect local inbound Megolm keys and server-stored room keys
            let mut sessions: Vec<BackupSessionItem> = Vec::new();
            if let Ok(entries) = core.store().e2ee_list_entries("megolm_inbound") {
                for (_key, raw) in entries {
                    let raw = Zeroizing::new(raw);
                    if let Ok(item) = serde_json::from_slice::<BackupSessionItem>(&raw) {
                        sessions.push(item);
                    }
                }
            }
            if let Ok(server_keys) = core.api().e2ee_get_my_room_keys().await {
                let converted: Vec<BackupSessionItem> = server_keys
                    .into_iter()
                    .map(|k| BackupSessionItem {
                        conversation_id: k.conversation_id,
                        session_id: k.session_id,
                        session_key: k.session_key,
                        sender_device_id: k.sender_device_id,
                        epoch: Some(k.epoch as u64),
                    })
                    .collect();
                sessions = merge_backup_sessions(sessions, converted);
            }

            // Merge with any existing cloud backup readable by the key
            if let Ok(existing_val) = core.api().e2ee_get_backup().await {
                if let Some((ct, iv, salt, _)) = Self::extract_backup_envelope(&existing_val) {
                    if let Ok(remote) =
                        decrypt_backup_with_recovery_key(&ct, &iv, &salt, &recovery_key)
                    {
                        sessions = merge_backup_sessions(sessions, remote);
                    }
                }
            }

            if sessions.is_empty() {
                return Err(
                    "Nenhuma sessão criptografada local encontrada para enviar ao backup."
                        .to_string(),
                );
            }

            let rk_for_encrypt = recovery_key.clone();
            let encrypted = tokio::task::spawn_blocking(move || {
                encrypt_backup_with_recovery_key(&sessions, &rk_for_encrypt, None)
                    .map_err(|e| format!("Falha ao criptografar backup: {e}"))
            })
            .await
            .map_err(|e| format!("Erro interno: {e}"))??;

            let payload = E2eeBackupPayload {
                ciphertext: Some(encrypted.ciphertext),
                backup_ciphertext: Some(encrypted.backup_ciphertext),
                iv: encrypted.iv,
                salt: Some(encrypted.salt),
                key_count: Some(encrypted.key_count as u32),
                version: encrypted.version,
                backup_public_key: None,
                wrapped_private_key: None,
            };

            core.api()
                .e2ee_upload_backup(&payload)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<usize, String>(encrypted.key_count)
        });

        if let Some(prev) = self.action_abort.take() {
            prev.abort();
        }
        self.action_abort = Some(task.abort_handle());
        self.action_task = Some(cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                modal.action_abort = None;
                modal.is_busy = false;
                match res {
                    Ok(Ok(count)) => {
                        modal.backup_status = CloudBackupStatus {
                            checked: true,
                            exists: true,
                            key_count: count,
                        };
                        modal.success_message = Some(format!(
                            "Backup ativado com sucesso! {count} chave(s) de conversa protegidas na nuvem."
                        ));
                        modal.bridge.update(cx, |b, cx| b.refresh_snapshot(cx));
                    }
                    Ok(Err(err)) => modal.error_message = Some(err),
                    Err(err) => modal.error_message = Some(err.to_string()),
                }
                cx.notify();
            });
        }));
    }

    fn restore_cloud_backup(&mut self, cx: &mut Context<Self>) {
        if self.is_busy {
            return;
        }
        let recovery_key = Zeroizing::new(self.restore_input.trim().to_string());
        if recovery_key.is_empty() {
            self.error_message = Some("Informe a chave de recuperação (ZVC-...).".to_string());
            cx.notify();
            return;
        }
        if let Err(err) = parse_recovery_key(&recovery_key) {
            self.error_message = Some(format!("Chave de recuperação inválida: {err}"));
            cx.notify();
            return;
        }

        self.is_busy = true;
        self.error_message = None;
        self.success_message = None;
        cx.notify();

        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };

        let task = rt.spawn(async move {
            let backup_val = core
                .api()
                .e2ee_get_backup()
                .await
                .map_err(|e| format!("Falha ao obter backup do servidor: {e}"))?;

            let (ciphertext, iv, salt, _) = Self::extract_backup_envelope(&backup_val)
                .filter(|(ct, iv, _, _)| !ct.is_empty() && !iv.is_empty())
                .ok_or_else(|| "Nenhum backup de chaves encontrado na sua conta.".to_string())?;

            let rk = recovery_key.clone();
            let sessions = tokio::task::spawn_blocking(move || {
                decrypt_backup_with_recovery_key(&ciphertext, &iv, &salt, &rk)
                    .map_err(|_| "Chave de recuperação incorreta ou backup corrompido.".to_string())
            })
            .await
            .map_err(|e| format!("Erro interno na descriptografia: {e}"))??;

            let mut restored_count = 0usize;
            for item in &sessions {
                if !item.conversation_id.is_empty()
                    && !item.session_id.is_empty()
                    && !item.session_key.is_empty()
                {
                    if let Ok(bytes) = serde_json::to_vec(item).map(Zeroizing::new) {
                        if core
                            .store()
                            .e2ee_set("megolm_inbound", &item.session_id, &bytes)
                            .is_ok()
                        {
                            restored_count += 1;
                        }
                    }
                }
            }

            if restored_count > 0 {
                let _ = core.redecrypt_cached_messages().await;
            }

            Ok::<usize, String>(restored_count)
        });

        if let Some(prev) = self.action_abort.take() {
            prev.abort();
        }
        self.action_abort = Some(task.abort_handle());
        self.action_task = Some(cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                modal.action_abort = None;
                modal.is_busy = false;
                match res {
                    Ok(Ok(count)) => {
                        modal.clear_secrets();
                        modal.success_message = Some(format!(
                            "Backup restaurado! {count} sessão(ões) criptografada(s) importada(s) localmente."
                        ));
                        modal.bridge.update(cx, |b, cx| {
                            b.refresh_snapshot(cx);
                            b.close_modal(cx);
                        });
                    }
                    Ok(Err(err)) => modal.error_message = Some(err),
                    Err(err) => modal.error_message = Some(err.to_string()),
                }
                cx.notify();
            });
        }));
    }

    fn render_mode_tabs(&self, palette: ThemePalette, cx: &mut Context<Self>) -> Div {
        let is_gen = self.mode == RecoveryMode::Generate;
        div()
            .flex()
            .gap(px(8.0))
            .child(
                div()
                    .id("recovery-tab-generate")
                    .flex_1()
                    .h(px(36.0))
                    .rounded(px(8.0))
                    .bg(if is_gen {
                        rgb(palette.bg_active)
                    } else {
                        rgb(palette.bg_darker)
                    })
                    .border_1()
                    .border_color(if is_gen {
                        rgb(palette.brand)
                    } else {
                        rgba(palette.border_subtle)
                    })
                    .hover(|s| s.bg(rgb(palette.bg_hover)))
                    .text_color(rgb(palette.text_primary))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.mode = RecoveryMode::Generate;
                        this.error_message = None;
                        this.success_message = None;
                        cx.notify();
                    }))
                    .child("Gerar Chave"),
            )
            .child(
                div()
                    .id("recovery-tab-restore")
                    .flex_1()
                    .h(px(36.0))
                    .rounded(px(8.0))
                    .bg(if !is_gen {
                        rgb(palette.bg_active)
                    } else {
                        rgb(palette.bg_darker)
                    })
                    .border_1()
                    .border_color(if !is_gen {
                        rgb(palette.brand)
                    } else {
                        rgba(palette.border_subtle)
                    })
                    .hover(|s| s.bg(rgb(palette.bg_hover)))
                    .text_color(rgb(palette.text_primary))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.mode = RecoveryMode::Restore;
                        this.error_message = None;
                        this.success_message = None;
                        window.focus(&this.restore_focus);
                        cx.notify();
                    }))
                    .child("Restaurar Backup"),
            )
    }

    fn render_generate_mode(&self, palette: ThemePalette, cx: &mut Context<Self>) -> Div {
        let key_str = self
            .generated_key
            .as_ref()
            .map(|k| k.recovery_key.clone())
            .unwrap_or_else(|| "Indisponível".to_string());
        let can_activate =
            self.confirmed_safekeeping && !self.is_busy && self.generated_key.is_some();

        let mut activate_btn = div()
            .id("recovery-activate-backup")
            .h(px(38.0))
            .rounded(px(8.0))
            .bg(rgb(palette.brand))
            .text_color(rgb(0xffffff))
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .flex()
            .items_center()
            .justify_center()
            .child(if self.is_busy {
                "Criptografando e enviando..."
            } else {
                "Ativar Backup Criptografado na Nuvem"
            });

        if can_activate {
            activate_btn = activate_btn
                .cursor_pointer()
                .hover(|s| s.bg(rgb(palette.brand_hover)))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.create_cloud_backup(cx);
                }));
        } else {
            activate_btn = activate_btn.opacity(0.55).cursor_default();
        }

        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .p(px(12.0))
                    .rounded(px(8.0))
                    .bg(rgba(0xf0b2321a))
                    .border_1()
                    .border_color(rgba(0xf0b23244))
                    .text_color(rgb(IDLE_YELLOW))
                    .text_xs()
                    .child("Guarde esta chave em um gerenciador de senhas ou local seguro. Sem ela, mensagens criptografadas antigas não poderão ser recuperadas em novos dispositivos."),
            )
            .child(
                div()
                    .p(px(14.0))
                    .rounded(px(10.0))
                    .bg(rgb(palette.bg_darkest))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_color(rgb(palette.text_muted))
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .child("SUA CHAVE DE RECUPERAÇÃO"),
                            )
                            .child(
                                div()
                                    .id("recovery-regenerate-btn")
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .bg(rgb(palette.bg_elevated))
                                    .hover(|s| s.bg(rgb(palette.bg_hover)))
                                    .text_color(rgb(palette.text_secondary))
                                    .text_xs()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.regenerate_key(cx);
                                    }))
                                    .child(svg_icon("icons/refresh-cw.svg", 12.0, rgb(palette.text_secondary)))
                                    .child("Nova Chave"),
                            ),
                    )
                    .child(
                        div()
                            .p(px(12.0))
                            .rounded(px(8.0))
                            .bg(rgb(palette.bg_darker))
                            .text_color(rgb(palette.text_primary))
                            .text_sm()
                            .font_family("monospace")
                            .font_weight(FontWeight::BOLD)
                            .child(key_str),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("recovery-copy-btn")
                                    .flex_1()
                                    .h(px(36.0))
                                    .rounded(px(8.0))
                                    .bg(if self.copied {
                                        rgb(SPEAKING_GREEN)
                                    } else {
                                        rgb(palette.bg_elevated)
                                    })
                                    .hover(|s| {
                                        if self.copied {
                                            s.bg(rgb(SPEAKING_GREEN))
                                        } else {
                                            s.bg(rgb(palette.bg_hover))
                                        }
                                    })
                                    .text_color(if self.copied {
                                        rgb(0xffffff)
                                    } else {
                                        rgb(palette.text_primary)
                                    })
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(6.0))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.copy_generated_key(cx);
                                    }))
                                    .child(if self.copied {
                                        "Copiada para a Área de Transferência"
                                    } else {
                                        "Copiar Chave"
                                    }),
                            )
                            .child(
                                div()
                                    .id("recovery-save-txt-btn")
                                    .px(px(14.0))
                                    .h(px(36.0))
                                    .rounded(px(8.0))
                                    .bg(rgb(palette.bg_elevated))
                                    .hover(|s| s.bg(rgb(palette.bg_hover)))
                                    .text_color(rgb(palette.text_primary))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_generated_key_txt(cx);
                                    }))
                                    .child("Salvar .txt"),
                            ),
                    ),
            )
            .child(
                div()
                    .id("recovery-confirm-check")
                    .p(px(10.0))
                    .rounded(px(8.0))
                    .bg(rgb(palette.bg_darker))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.confirmed_safekeeping = !this.confirmed_safekeeping;
                        cx.notify();
                    }))
                    .child({
                        let mut box_div = div()
                            .w(px(18.0))
                            .h(px(18.0))
                            .rounded(px(4.0))
                            .bg(if self.confirmed_safekeeping {
                                rgb(SPEAKING_GREEN)
                            } else {
                                rgb(palette.bg_darkest)
                            })
                            .border_1()
                            .border_color(if self.confirmed_safekeeping {
                                rgb(SPEAKING_GREEN)
                            } else {
                                rgba(palette.border_subtle)
                            })
                            .flex()
                            .items_center()
                            .justify_center();
                        if self.confirmed_safekeeping {
                            box_div = box_div.child(svg_icon("icons/check.svg", 12.0, rgb(0xffffff)));
                        }
                        box_div
                    })
                    .child(
                        div()
                            .flex_1()
                            .text_color(rgb(palette.text_secondary))
                            .text_xs()
                            .child("Confirmo que salvei esta chave de recuperação em um local seguro."),
                    ),
            )
            .child(activate_btn)
    }

    fn render_restore_mode(
        &self,
        palette: ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let focus = self.restore_focus.clone();
        let focused = focus.is_focused(window);
        let is_empty = self.restore_input.is_empty();
        let can_restore = !self.restore_input.trim().is_empty() && !self.is_busy;
        let display = if is_empty {
            "ZVC-XXXXXXXX-XXXXXXXX-XXXXXXXX-XXXXXXXX".to_string()
        } else {
            (*self.restore_input).clone()
        };

        let mut restore_btn = div()
            .id("recovery-restore-submit")
            .h(px(38.0))
            .rounded(px(8.0))
            .bg(rgb(palette.brand))
            .text_color(rgb(0xffffff))
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .flex()
            .items_center()
            .justify_center()
            .child(if self.is_busy {
                "Restaurando backup..."
            } else {
                "Restaurar Backup E2EE"
            });

        if can_restore {
            restore_btn = restore_btn
                .cursor_pointer()
                .hover(|s| s.bg(rgb(palette.brand_hover)))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.restore_cloud_backup(cx);
                }));
        } else {
            restore_btn = restore_btn.opacity(0.55).cursor_default();
        }

        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .text_color(rgb(palette.text_secondary))
                    .text_xs()
                    .child("Informe sua chave de recuperação (formato ZVC-...) para descriptografar e restaurar suas chaves de conversa armazenadas na nuvem."),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("recovery-restore-input")
                            .track_focus(&focus)
                            .flex_1()
                            .h(px(40.0))
                            .px(px(12.0))
                            .rounded(px(8.0))
                            .bg(rgb(palette.bg_darkest))
                            .border_1()
                            .border_color(if focused {
                                rgb(palette.brand)
                            } else {
                                rgba(palette.border_subtle)
                            })
                            .flex()
                            .items_center()
                            .text_xs()
                            .font_family("monospace")
                            .text_color(if is_empty {
                                rgb(palette.text_muted)
                            } else {
                                rgb(palette.text_primary)
                            })
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                cx.stop_propagation();
                                window.focus(&focus);
                            })
                            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                                if ev.keystroke.key == "escape" {
                                    return;
                                }
                                let clipboard =
                                    cx.read_from_clipboard().and_then(|item| item.text());
                                if handle_text_input_key_with_clipboard(
                                    &mut *this.restore_input,
                                    ev,
                                    128,
                                    clipboard.as_deref(),
                                ) {
                                    if !this.restore_input.trim().is_empty() && !this.is_busy {
                                        this.restore_cloud_backup(cx);
                                    }
                                } else {
                                    this.error_message = None;
                                    cx.notify();
                                }
                            }))
                            .child(display),
                    )
                    .child(
                        div()
                            .id("recovery-paste-btn")
                            .h(px(40.0))
                            .px(px(12.0))
                            .rounded(px(8.0))
                            .bg(rgb(palette.bg_elevated))
                            .hover(|s| s.bg(rgb(palette.bg_hover)))
                            .text_color(rgb(palette.text_primary))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.paste_restore_key(cx);
                            }))
                            .child("Colar"),
                    ),
            )
            .child(restore_btn)
    }
}

impl Render for RecoveryKeyModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.bridge.read(cx).palette();
        let status_badge = if !self.backup_status.checked {
            pill_badge("Verificando...", palette.bg_active, palette.text_muted)
        } else if self.backup_status.exists {
            pill_badge(
                format!("Backup: {} chave(s)", self.backup_status.key_count),
                SPEAKING_GREEN,
                0xffffff,
            )
        } else {
            pill_badge("Sem backup na nuvem", palette.bg_active, palette.text_secondary)
        };

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_color(rgb(palette.text_primary))
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .child("Chave de Recuperação E2EE"),
                    )
                    .child(status_badge),
            )
            .child(
                svg_icon_button("recovery-modal-close", "icons/x.svg", false, false).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.bridge.update(cx, |b, cx| b.close_modal(cx));
                    }),
                ),
            );

        let body = match self.mode {
            RecoveryMode::Generate => self.render_generate_mode(palette, cx),
            RecoveryMode::Restore => self.render_restore_mode(palette, window, cx),
        };

        let footer = div()
            .pt(px(4.0))
            .border_t_1()
            .border_color(rgba(palette.border_subtle))
            .flex()
            .items_center()
            .justify_end()
            .child(
                div()
                    .id("recovery-modal-cancel")
                    .px(px(14.0))
                    .py(px(7.0))
                    .rounded(px(6.0))
                    .bg(rgb(palette.bg_elevated))
                    .hover(|s| s.bg(rgb(palette.bg_hover)))
                    .text_color(rgb(palette.text_primary))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.bridge.update(cx, |b, cx| b.close_modal(cx));
                    }))
                    .child("Cancelar"),
            );

        let mut card = div()
            .id("recovery-key-modal-card")
            .track_focus(&self.modal_focus)
            .w(px(480.0))
            .p(px(20.0))
            .rounded(px(12.0))
            .bg(rgb(palette.bg_dark))
            .border_1()
            .border_color(rgba(palette.border_subtle))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    window.focus(&this.modal_focus);
                }),
            )
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.bridge.update(cx, |b, cx| b.close_modal(cx));
                }
            }))
            .child(header)
            .child(self.render_mode_tabs(palette, cx))
            .child(body);

        if let Some(err) = &self.error_message {
            card = card.child(
                div()
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .bg(rgba(0xda373c22))
                    .text_color(rgb(DND_RED))
                    .text_xs()
                    .child(err.clone()),
            );
        }

        if let Some(ok) = &self.success_message {
            card = card.child(
                div()
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .bg(rgba(0x23a55a22))
                    .text_color(rgb(SPEAKING_GREEN))
                    .text_xs()
                    .child(ok.clone()),
            );
        }

        card.child(footer)
    }
}
