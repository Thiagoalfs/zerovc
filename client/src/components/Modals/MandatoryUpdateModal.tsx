import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { AlertTriangle, Download, Sparkles } from 'lucide-react';
import {
  AppModal,
  AppModalHeader,
  AppModalBody,
  AppModalFooter,
} from '@/components/ui/app-modal';
import { ModalButton } from '@/components/ui/modal-button';
import { MODAL_DESCRIPTION_CLASS } from '../../constants/modalTypography';
import { isTauri } from '../../lib/platform';
import { useRegisteredGamesStore } from '../../stores/registeredGamesStore';

export interface MandatoryUpdateModalProps {
  isOpen: boolean;
  version: string;
  releaseNotes?: string | Array<{ version: string; note: string }>;
}

interface UpdateProgressPayload {
  percent?: number;
  bytesPerSecond?: number;
  transferred?: number;
  total?: number;
  installing?: boolean;
}

const MAX_MIGRATED_PAYLOAD_BYTES = 480 * 1024;
const ALLOWED_MIGRATED_PREFERENCE_KEYS = [
  // Theme, layout & accessibility
  'zerovc_theme',
  'zerovc_accent_color',
  'zerovc_chat_density',
  'zerovc_ui_zoom',
  'zerovc_autoplay_gifs',
  'zerovc_channellist_width',
  'zerovc_memberlist_width',
  'zerovc_reduced_motion',
  'zerovc_chat_font_size',
  'zerovc_high_contrast',
  'zerovc_tts_enabled',
  'zerovc_server_members_open',
  'zerovc_group_members_open',
  // System & window
  'zerovc_minimize_to_tray',
  'zerovc_auto_start',
  'zerovc_hardware_acceleration',
  // Sounds & notifications
  'zerovc_sounds_enabled',
  'zerovc_sound_volume',
  'zerovc_sound_channel_events',
  'zerovc_sound_user_join_leave',
  'zerovc_sound_stream_events',
  'zerovc_sound_mute_events',
  'zerovc_sound_message_events',
  'zerovc_notifications_desktop',
  'zerovc_haptic_feedback',
  // Audio, video & voice
  'zerovc_audio_proc_mode',
  'zerovc_rnnoise_level',
  'zerovc_vad_auto_sensitivity',
  'zerovc_vad_sensitivity',
  'zerovc_vad_hangover',
  'zerovc_echo_cancellation',
  'zerovc_noise_suppression',
  'zerovc_auto_gain_control',
  'zerovc_dm_privacy',
  'zerovc_input_mode',
  'zerovc_input_volume',
  'zerovc_output_volume',
  'zerovc_show_voice_users_bar',
  'zerovc_audio_input_device',
  'zerovc_audio_output_device',
  'zerovc_call_audio_output_device',
  'zerovc_video_device',
  'zerovc_user_volumes',
  'zerovc_stream_volumes',
  'zerovc_user_muted',
  'zerovc_user_deafened',
  // Streamer mode, guild mute preferences & device identity
  'zerovc_streamer_mode_settings',
  'zerovc_muted_guilds',
  'zerovc_device_id',
] as const;

function formatVersionLabel(version: string): string {
  const clean = version.trim().replace(/^[vV]/, '');
  return clean ? `v${clean}` : 'v2.0.0';
}

function formatReleaseNotes(
  releaseNotes?: string | Array<{ version: string; note: string }>
): string | null {
  if (!releaseNotes) return null;
  if (typeof releaseNotes === 'string') {
    const trimmed = releaseNotes.trim();
    return trimmed || null;
  }
  if (Array.isArray(releaseNotes)) {
    const lines = releaseNotes
      .map((entry) => (entry?.note ? `${entry.version ? `${entry.version}: ` : ''}${entry.note}` : ''))
      .filter(Boolean);
    return lines.length > 0 ? lines.join('\n') : null;
  }
  return null;
}

function formatBytesMB(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function formatUpdateError(err: unknown): string {
  const raw = typeof err === 'string' ? err : (err as { message?: string })?.message || String(err || '');
  if (raw.includes('update-auth-cancelled')) {
    return 'Autenticação cancelada pelo usuário. Autorize a instalação para continuar.';
  }
  if (raw.includes('linux-package-manual-update')) {
    return 'Atualização automática indisponível para este pacote Linux. Baixe a nova versão pela página de download aberta no navegador.';
  }
  return raw || 'Falha ao baixar ou instalar a atualização.';
}

/**
 * Collects legacy `zerovc_*` localStorage keys and `registeredGamesStore` state
 * in the exact JSON shape expected by `zerovc-core::storage::sqlite::import_migrated_settings`.
 */
function collectMigratedSettings(): Record<string, unknown> {
  const payload: Record<string, unknown> = {};
  const encoder = typeof TextEncoder !== 'undefined' ? new TextEncoder() : null;
  let approxBytes = 2;

  const tryInsert = (key: string, value: unknown): boolean => {
    try {
      const serialized = JSON.stringify(value);
      const entryBytes = (encoder ? encoder.encode(key).length + encoder.encode(serialized).length : key.length + serialized.length) + 8;
      if (approxBytes + entryBytes > MAX_MIGRATED_PAYLOAD_BYTES) {
        return false;
      }
      payload[key] = value;
      approxBytes += entryBytes;
      return true;
    } catch {
      return false;
    }
  };

  // Prioritize registered games in Zustand persist shape expected by extract_games().
  const storeGames = useRegisteredGamesStore.getState().games;
  if (storeGames.length > 0) {
    tryInsert('zerovc_registered_games', {
      state: { games: storeGames },
      version: 0,
    });
  } else if (typeof localStorage !== 'undefined') {
    try {
      const rawGames = localStorage.getItem('zerovc_registered_games');
      if (rawGames) {
        try {
          tryInsert('zerovc_registered_games', JSON.parse(rawGames));
        } catch {
          tryInsert('zerovc_registered_games', rawGames);
        }
      }
    } catch {
      // Ignore storage read failure
    }
  }

  if (typeof localStorage !== 'undefined') {
    try {
      for (const key of ALLOWED_MIGRATED_PREFERENCE_KEYS) {
        const value = localStorage.getItem(key);
        if (value === null) continue;
        tryInsert(key, value);
      }
    } catch {
      // Ignore storage read failure
    }
  }

  return payload;
}

export const MandatoryUpdateModal: React.FC<MandatoryUpdateModalProps> = ({
  isOpen,
  version,
  releaseNotes,
}) => {
  const [isUpdating, setIsUpdating] = useState(false);
  const [progress, setProgress] = useState<UpdateProgressPayload | null>(null);
  const [error, setError] = useState<string | null>(null);
  const updatingRef = useRef(false);

  const shouldRender = isOpen && isTauri();
  const formattedVersion = useMemo(() => formatVersionLabel(version), [version]);
  const notesText = useMemo(() => formatReleaseNotes(releaseNotes), [releaseNotes]);

  useEffect(() => {
    if (!shouldRender) return;

    let disposed = false;
    const unlisteners: Array<() => void> = [];

    void import('@tauri-apps/api/event')
      .then(async ({ listen }) => {
        const unsubProgress = await listen<UpdateProgressPayload>('update-progress', (ev) => {
          if (!disposed) {
            setProgress(ev.payload ?? null);
          }
        });
        if (disposed) {
          unsubProgress();
          return;
        }
        unlisteners.push(unsubProgress);

        const unsubResult = await listen<{ status?: string; message?: string }>(
          'update-check-result',
          (ev) => {
            if (disposed) return;
            if (ev.payload?.status === 'error') {
              if (updatingRef.current) return;
              setError(formatUpdateError(ev.payload.message));
              setIsUpdating(false);
            }
          }
        );
        if (disposed) {
          unsubResult();
          return;
        }
        unlisteners.push(unsubResult);
      })
      .catch(() => {});

    return () => {
      disposed = true;
      for (const unsub of unlisteners) {
        unsub();
      }
    };
  }, [shouldRender]);

  const handleUpdateNow = useCallback(async () => {
    if (updatingRef.current || !isTauri()) return;
    updatingRef.current = true;
    setIsUpdating(true);
    setError(null);
    setProgress(null);

    try {
      const { invoke } = await import('@tauri-apps/api/core');
      const settings = collectMigratedSettings();
      await invoke('export_migrated_settings', { settings });
      await invoke('restart_to_update');
    } catch (err) {
      setError(formatUpdateError(err));
      setIsUpdating(false);
      updatingRef.current = false;
    }
  }, []);

  if (!shouldRender) return null;

  const pct = Math.max(0, Math.min(100, Math.round(progress?.percent ?? 0)));
  const hasTransferStats = Boolean(progress?.total && progress.total > 0);

  return (
    <AppModal
      isOpen={shouldRender}
      onClose={() => {}}
      closeOnBackdrop={false}
      closeOnEsc={false}
      size="md"
      zIndex={99999999}
      titleId="mandatory-update-modal-title"
      backdropClassName="bg-black/85 backdrop-blur-md"
    >
      <AppModalHeader
        title={
          <span className="flex items-center gap-2.5">
            <span className="inline-flex h-8 w-8 items-center justify-center rounded-xl bg-brand-500/20 text-brand-400">
              <Sparkles className="w-4 h-4" />
            </span>
            <span>{`ZeroVC ${formattedVersion} — Nova versão nativa`}</span>
          </span>
        }
        subtitle="Atualização obrigatória necessária para continuar"
        titleId="mandatory-update-modal-title"
      />

      <AppModalBody>
        <p className={MODAL_DESCRIPTION_CLASS}>
          Uma nova versão principal do ZeroVC está disponível. Suas configurações locais e jogos
          registrados serão migrados automaticamente antes de reiniciar o aplicativo.
        </p>

        {notesText && (
          <div className="rounded-xl bg-background-darkest/80 border border-white/5 p-3 text-xs text-gray-300 max-h-32 overflow-y-auto whitespace-pre-wrap leading-relaxed select-text">
            {notesText}
          </div>
        )}

        {(isUpdating || progress !== null) && (
          <div className="space-y-2 rounded-xl bg-background-darkest/70 border border-white/5 p-3.5">
            <div className="flex items-center justify-between text-xs text-gray-300">
              <span className="font-medium">
                {progress?.installing
                  ? 'Instalando atualização...'
                  : pct > 0
                    ? `Baixando atualização... ${pct}%`
                    : 'Preparando atualização...'}
              </span>
              {hasTransferStats && progress?.transferred !== undefined && progress?.total !== undefined && (
                <span className="font-mono text-[11px] text-gray-400">
                  {formatBytesMB(progress.transferred)} / {formatBytesMB(progress.total)}
                </span>
              )}
            </div>
            <div className="w-full h-2 rounded-full bg-white/10 overflow-hidden">
              <div
                className="h-full bg-brand-500 transition-[width] duration-200 ease-out rounded-full"
                style={{ width: `${progress?.installing ? 100 : pct}%` }}
              />
            </div>
          </div>
        )}

        {error && (
          <div className="flex items-start gap-2.5 rounded-xl bg-rose-500/10 border border-rose-500/30 p-3 text-xs text-rose-200">
            <AlertTriangle className="w-4 h-4 text-rose-400 flex-shrink-0 mt-0.5" />
            <div className="space-y-1 min-w-0">
              <p className="font-semibold text-rose-300">Não foi possível concluir a atualização</p>
              <p className="text-rose-200/90 break-words">{error}</p>
            </div>
          </div>
        )}

        <AppModalFooter align="end">
          <ModalButton
            type="primary"
            fullWidth
            onClick={handleUpdateNow}
            loading={isUpdating}
            disabled={isUpdating}
            prefix={!isUpdating ? <Download className="w-4 h-4" /> : undefined}
          >
            Atualizar agora
          </ModalButton>
        </AppModalFooter>
      </AppModalBody>
    </AppModal>
  );
};
