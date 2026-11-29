import { useEffect, useState } from 'react';
import { User } from '../types';
import { useAuthStore } from '../stores/authStore';
import { useGuildStore } from '../stores/guildStore';
import { useDMStore } from '../stores/dmStore';
import { useDMGroupStore } from '../stores/dmGroupStore';
import { useFriendStore } from '../stores/friendStore';
import { useVoiceStore } from '../stores/voiceStore';
import { getUniqueFriendUsers } from '../utils/friends';
import { formatAssetUrl } from '../lib/api';
import { getDominantColorFromImage, generateColorFromName } from '../lib/colorExtractor';

export interface VoiceParticipantUserOptions {
  metadata?: string | null;
  name?: string | null;
  isLocal?: boolean;
}

export function useVoiceParticipantUser(
  identity?: string | null,
  options?: VoiceParticipantUserOptions
) {
  const { user } = useAuthStore();
  const { activeGuild, guilds } = useGuildStore();
  const [dominantBg, setDominantBg] = useState<string>('#2b2d31');

  const meta = (() => {
    try {
      return options?.metadata ? JSON.parse(options.metadata) : null;
    } catch {
      return null;
    }
  })();

  const activeDMRecipient = useDMStore.getState().activeRoom?.recipient;
  const voiceDMRecipient = useVoiceStore.getState().dmRecipient;
  const allDMRooms = useDMStore.getState().rooms;
  const roomRecipient = identity
    ? allDMRooms?.find((r) => r.recipient?.id === identity)?.recipient
    : undefined;
  const dmUser =
    (identity && activeDMRecipient?.id === identity ? activeDMRecipient : null) ||
    (identity && voiceDMRecipient?.id === identity ? voiceDMRecipient : null) ||
    roomRecipient ||
    null;

  const guildMember = identity
    ? activeGuild?.members?.find((m) => m.id === identity) ||
      guilds.flatMap((g) => g.members || []).find((m) => m.id === identity)
    : undefined;

  const activeGroup = useDMGroupStore.getState().activeGroup;
  const groupMember = identity
    ? activeGroup?.members?.find((m) => m.id === identity)
    : undefined;
  const allGroups = useDMGroupStore.getState().groups;
  const anyGroupMember =
    identity && !groupMember
      ? allGroups?.flatMap((g) => g.members || []).find((m) => m.id === identity)
      : null;

  const friends = useFriendStore.getState().friends;
  const friendUser = identity
    ? getUniqueFriendUsers(friends, user?.id).find((u) => u.id === identity)
    : undefined;

  const isLocalUser = Boolean(options?.isLocal || (identity && identity === user?.id));

  const resolvedUser: User | null =
    (isLocalUser ? user : null) ||
    guildMember ||
    dmUser ||
    groupMember ||
    anyGroupMember ||
    friendUser ||
    null;

  const fallbackName =
    options?.name && options.name !== identity ? options.name : null;

  const displayName: string =
    resolvedUser?.display_name ||
    resolvedUser?.username ||
    meta?.display_name ||
    meta?.username ||
    fallbackName ||
    'Usuário';

  const avatarUrl: string | null =
    resolvedUser?.avatar_url ||
    meta?.avatar_url ||
    (isLocalUser ? user?.avatar_url : undefined) ||
    null;

  const targetUser: User = resolvedUser || {
    id: identity || '',
    username: meta?.username || fallbackName || 'Usuário',
    display_name: displayName,
    avatar_url: avatarUrl || undefined,
    status: 'online',
  };

  useEffect(() => {
    let isMounted = true;
    if (avatarUrl) {
      getDominantColorFromImage(formatAssetUrl(avatarUrl), displayName).then((color) => {
        if (isMounted) setDominantBg(color);
      });
    } else {
      setDominantBg(generateColorFromName(displayName || identity || ''));
    }
    return () => {
      isMounted = false;
    };
  }, [avatarUrl, displayName, identity]);

  return {
    resolvedUser,
    targetUser,
    displayName,
    avatarUrl,
    meta,
    dmUser,
    dominantBg,
  };
}
