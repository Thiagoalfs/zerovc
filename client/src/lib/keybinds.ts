import { isDesktop, getDesktopAPI } from './platform';

export type ShortcutId = 'toggle_mute' | 'toggle_deafen' | 'toggle_screenshare' | 'ptt_key';

export interface ShortcutConfig {
  id: ShortcutId;
  name: string;
  description: string;
  defaultKey: string;
  storageKey: string;
  electronAction: string;
}

export const SHORTCUTS: ShortcutConfig[] = [
  {
    id: 'toggle_mute',
    name: 'Mutar / Desmutar Microfone',
    description: 'Alterna rapidamente o estado do seu microfone em qualquer canal de voz.',
    defaultKey: 'Control+Shift+M',
    storageKey: 'zerovc_keybind_mute',
    electronAction: 'toggle-mute',
  },
  {
    id: 'toggle_deafen',
    name: 'Silenciar / Ouvir Áudio (Deafen)',
    description: 'Silencia simultaneamente todo o áudio recebido e o seu microfone.',
    defaultKey: 'Control+Shift+D',
    storageKey: 'zerovc_keybind_deafen',
    electronAction: 'toggle-deafen',
  },
  {
    id: 'toggle_screenshare',
    name: 'Iniciar / Parar Transmissão de Tela',
    description: 'Abre o seletor de transmissão ou encerra a captura atual.',
    defaultKey: 'Control+Shift+S',
    storageKey: 'zerovc_keybind_screenshare',
    electronAction: 'toggle-screenshare',
  },
  {
    id: 'ptt_key',
    name: 'Tecla Push-to-Talk (PTT)',
    description: 'Mantenha pressionada para falar no modo Push-to-Talk.',
    defaultKey: 'Space',
    storageKey: 'zerovc_ptt_key',
    electronAction: 'ptt',
  },
];

export const registeredGlobalActions = new Set<string>();

export const normalizeEventKey = (e: KeyboardEvent): string => {
  let keyName = e.code || e.key;
  if (keyName.startsWith('Key')) keyName = keyName.slice(3);
  else if (keyName.startsWith('Digit')) keyName = keyName.slice(5);
  else if (keyName === 'Space' || keyName === ' ') keyName = 'Space';
  return keyName;
};

export const eventToKeyCombo = (e: KeyboardEvent): string => {
  const parts: string[] = [];
  if (e.ctrlKey || e.metaKey) parts.push('Control');
  if (e.shiftKey) parts.push('Shift');
  if (e.altKey) parts.push('Alt');
  parts.push(normalizeEventKey(e));
  return parts.join('+');
};

export const syncElectronShortcuts = async (bindingsOverride?: Record<string, string>) => {
  registeredGlobalActions.clear();
  const desktopAPI = getDesktopAPI();
  if (!isDesktop() || !desktopAPI?.registerGlobalShortcut) return;
  try {
    await desktopAPI.unregisterAllShortcuts?.();
  } catch {}
  for (const sc of SHORTCUTS) {
    if (sc.id === 'ptt_key') continue; // PTT is handled in renderer
    const key = bindingsOverride?.[sc.id] ?? localStorage.getItem(sc.storageKey) ?? sc.defaultKey;
    if (key) {
      const accelerator = key.replace(/Control/g, 'CommandOrControl');
      try {
        const ok = await desktopAPI.registerGlobalShortcut(accelerator, sc.electronAction);
        if (ok) registeredGlobalActions.add(sc.electronAction);
      } catch {}
    }
  }
};
