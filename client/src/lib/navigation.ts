export interface NavChannelDetail {
  guildId: string;
  channelId?: string;
  select?: boolean;
}

const NAV_HOME_EVENT = 'zerovc:nav-home';
const NAV_CHANNEL_EVENT = 'zerovc:nav-channel';
const LEGACY_NAV_CHANNEL_EVENT = 'navigate-channel';

/**
 * Requests navigation back to the Home (friends / DMs) view.
 */
export function emitNavHome(target: 'friends' = 'friends'): void {
  if (typeof window === 'undefined') return;
  window.dispatchEvent(new CustomEvent(NAV_HOME_EVENT, { detail: { target } }));
}

/**
 * Requests navigation to a guild channel (or guild root when channelId is empty).
 */
export function emitNavChannel(guildId: string, channelId?: string, select = false): void {
  if (typeof window === 'undefined') return;
  window.dispatchEvent(
    new CustomEvent<NavChannelDetail>(NAV_CHANNEL_EVENT, {
      detail: { guildId, channelId, select },
    })
  );
}

/**
 * Subscribes to both modern (`zerovc:nav-*`) and legacy (`navigate-channel`) window events.
 */
export function subscribeNavigationEvents(handlers: {
  onNavHome: () => void;
  onNavChannel: (detail: NavChannelDetail) => void;
}): () => void {
  if (typeof window === 'undefined') return () => {};

  const handleNavHome = () => handlers.onNavHome();
  const handleNavChannel = (e: Event) => {
    const detail = (e as CustomEvent<NavChannelDetail>).detail;
    if (detail?.guildId) handlers.onNavChannel(detail);
  };
  const handleLegacyNavChannel = (e: Event) => {
    const detail = (e as CustomEvent<NavChannelDetail>).detail;
    if (detail?.guildId) handlers.onNavChannel({ ...detail, select: true });
  };

  window.addEventListener(NAV_HOME_EVENT, handleNavHome);
  window.addEventListener(NAV_CHANNEL_EVENT, handleNavChannel);
  window.addEventListener(LEGACY_NAV_CHANNEL_EVENT, handleLegacyNavChannel);

  return () => {
    window.removeEventListener(NAV_HOME_EVENT, handleNavHome);
    window.removeEventListener(NAV_CHANNEL_EVENT, handleNavChannel);
    window.removeEventListener(LEGACY_NAV_CHANNEL_EVENT, handleLegacyNavChannel);
  };
}
