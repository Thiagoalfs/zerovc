import { useMemo } from 'react';
import { useAuthStore } from '../stores/authStore';
import { useGuildStore } from '../stores/guildStore';
import { Guild, User, Role, Permissions } from '../types';
import { resolveMemberPermissions } from '../utils/permissions';

export interface GuildPermissionsResult {
  currentUserRoles: Role[];
  currentUserPerms: number;
  currentUserHighestPos: number;
  isCurrentOwner: boolean;
  hasAdmin: boolean;
  canManageGuild: boolean;
  canManageRoles: boolean;
  canManageChannels: boolean;
  canKick: boolean;
  canBan: boolean;
  canMute: boolean;
  canManageMessages: boolean;
  canSendTTS: boolean;
  canUseCommands: boolean;
  canMuteVoice: boolean;
  canDeafenVoice: boolean;
  canMoveMembers: boolean;
  canModerateMember: (targetUser: User | { id: string; roles?: Role[] }) => {
    isMe: boolean;
    isTargetOwner: boolean;
    targetHighestPos: number;
    isHierarchyAllowed: boolean;
  };
}

export function useGuildPermissions(customGuild?: Guild | null): GuildPermissionsResult {
  const user = useAuthStore((s) => s.user);
  const activeGuild = useGuildStore((s) => (customGuild !== undefined ? null : s.activeGuild));
  const guild = customGuild !== undefined ? customGuild : activeGuild;

  return useMemo(() => {
    if (!guild || !user) {
      return {
        currentUserRoles: [],
        currentUserPerms: 0,
        currentUserHighestPos: 999999,
        isCurrentOwner: false,
        hasAdmin: false,
        canManageGuild: false,
        canManageRoles: false,
        canManageChannels: false,
        canKick: false,
        canBan: false,
        canMute: false,
        canManageMessages: false,
        canSendTTS: false,
        canUseCommands: false,
        canMuteVoice: false,
        canDeafenVoice: false,
        canMoveMembers: false,
        canModerateMember: () => ({
          isMe: false,
          isTargetOwner: false,
          targetHighestPos: 999999,
          isHierarchyAllowed: false,
        }),
      };
    }

    const {
      isOwner: isCurrentOwner,
      roles: currentUserRoles,
      permissions: currentUserPerms,
      highestPos: currentUserHighestPos,
    } = resolveMemberPermissions(guild, user);

    const hasAdmin = isCurrentOwner || (currentUserPerms & Permissions.ADMINISTRATOR) !== 0;
    const canManageGuild = isCurrentOwner || hasAdmin || (currentUserPerms & Permissions.MANAGE_GUILD) !== 0;
    const canManageRoles = isCurrentOwner || hasAdmin || (currentUserPerms & Permissions.MANAGE_ROLES) !== 0;
    const canManageChannels = isCurrentOwner || hasAdmin || (currentUserPerms & Permissions.MANAGE_CHANNELS) !== 0;
    const canKick = isCurrentOwner || hasAdmin || (currentUserPerms & Permissions.KICK_MEMBERS) !== 0;
    const canBan = isCurrentOwner || hasAdmin || (currentUserPerms & Permissions.BAN_MEMBERS) !== 0;
    const canMute = isCurrentOwner || hasAdmin || (currentUserPerms & Permissions.MUTE_MEMBERS) !== 0;
    const canManageMessages = isCurrentOwner || hasAdmin || (currentUserPerms & Permissions.MANAGE_MESSAGES) !== 0;
    const canSendTTS = isCurrentOwner || hasAdmin || (currentUserPerms & Permissions.SEND_TTS) !== 0;
    const canUseCommands = isCurrentOwner || hasAdmin || (currentUserPerms & Permissions.USE_COMMANDS) !== 0;
    const canMuteVoice = isCurrentOwner || hasAdmin || (currentUserPerms & Permissions.MUTE_VOICE) !== 0;
    const canDeafenVoice = isCurrentOwner || hasAdmin || (currentUserPerms & Permissions.DEAFEN_VOICE) !== 0;
    const canMoveMembers = isCurrentOwner || hasAdmin || (currentUserPerms & Permissions.MOVE_MEMBERS) !== 0;

    const canModerateMember = (targetUser?: User | { id: string; roles?: Role[] } | null) => {
      if (!targetUser || !targetUser.id) {
        return {
          isMe: false,
          isTargetOwner: false,
          targetHighestPos: 999999,
          isHierarchyAllowed: false,
        };
      }
      const isMe = String(targetUser.id).toLowerCase() === String(user.id).toLowerCase();
      const targetResolved = resolveMemberPermissions(guild, targetUser);
      const isTargetOwner = targetResolved.isOwner;
      const targetHighestPos = targetResolved.highestPos;

      const isHierarchyAllowed = !isMe && !isTargetOwner && (isCurrentOwner || currentUserHighestPos < targetHighestPos);

      return {
        isMe,
        isTargetOwner,
        targetHighestPos,
        isHierarchyAllowed,
      };
    };

    return {
      currentUserRoles,
      currentUserPerms,
      currentUserHighestPos,
      isCurrentOwner,
      hasAdmin,
      canManageGuild,
      canManageRoles,
      canManageChannels,
      canKick,
      canBan,
      canMute,
      canManageMessages,
      canSendTTS,
      canUseCommands,
      canMuteVoice,
      canDeafenVoice,
      canMoveMembers,
      canModerateMember,
    };
  }, [guild, user]);
}
