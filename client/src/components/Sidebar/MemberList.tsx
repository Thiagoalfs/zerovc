import React, { useMemo } from 'react';
import {
  Crown,
  VolumeX,
  Volume2,
  Hash,
  ArrowLeft,
  Search,
  Pin,
  Gamepad2,
  Music,
  Tv,
  Radio,
  Sparkles,
  Plus,
} from 'lucide-react';
import { useGuildStore } from '../../stores/guildStore';
import { useAuthStore } from '../../stores/authStore';
import { useFriendStore } from '../../stores/friendStore';
import { useDMStore } from '../../stores/dmStore';
import { User, Role, UserProfilePosition, DMGroup } from '../../types';
import { useSettingsStore } from '../../stores/settingsStore';
import { SidebarResizer } from './SidebarResizer';
import { ContextMenu } from '../ContextMenu';
import { UserAvatar } from '../Common/UserAvatar';
import { useUserContextMenu } from '../../hooks/useUserContextMenu';
import { getUserActivity, getActivityColorClass } from '../../utils/userActivity';
import { getUniqueFriendUsers } from '../../utils/friends';
import { getFormattedUsername, useStreamerModeStore } from '../../stores/streamerModeStore';

interface MemberListProps {
  variant?: 'guild' | 'group';
  group?: DMGroup | null;
  onAddGroupMembers?: () => void;
  footer?: React.ReactNode;
  isOpen: boolean;
  onClose?: () => void;
  onSelectUser?: (user: User, position?: UserProfilePosition) => void;
  onOpenDM?: (userId: string) => void;
  onOpenSearch?: () => void;
  onOpenPins?: () => void;
  isDragging?: boolean;
  dragOffset?: number | null;
  dragProgress?: number | null;
}

export const MemberList: React.FC<MemberListProps> = ({
  variant = 'guild',
  group = null,
  onAddGroupMembers,
  footer,
  isOpen,
  onClose,
  onSelectUser,
  onOpenDM,
  onOpenSearch,
  onOpenPins,
  isDragging = false,
  dragOffset = null,
  dragProgress = null,
}) => {
  const { activeGuild, activeChannel, guilds, guildVoiceStates } = useGuildStore();
  const { user: currentUser } = useAuthStore();
  const friends = useFriendStore((s) => s.friends);
  const dmRooms = useDMStore((s) => s.rooms);
  const { menu, closeContextMenu, handleUserContextMenu } = useUserContextMenu();
  const memberListWidth = useSettingsStore((s) => s.memberListWidth);
  useStreamerModeStore((s) => s.enabled && s.censorUsernames);

  const isGroupVariant = variant === 'group';
  const rawMembers = isGroupVariant ? (group?.members || []) : (activeGuild?.members || []);

  // Resolve real-time status for group members (fallback to friends / DM rooms / guilds if group payload lacks live status)
  const members = useMemo(() => {
    if (!isGroupVariant) return rawMembers;

    const liveUserMap = new Map<string, User>();
    guilds.forEach((g) => {
      g.members?.forEach((m) => {
        if (m.id && m.status && m.status !== 'offline') {
          liveUserMap.set(m.id, m);
        }
      });
    });
    dmRooms.forEach((r) => {
      if (r.recipient?.id && r.recipient.status && r.recipient.status !== 'offline') {
        liveUserMap.set(r.recipient.id, r.recipient);
      }
    });
    getUniqueFriendUsers(friends, currentUser?.id).forEach((u) => {
      if (u.id && u.status && u.status !== 'offline') {
        liveUserMap.set(u.id, u);
      }
    });

    return rawMembers.map((m) => {
      if (m.id === currentUser?.id && currentUser) {
        return {
          ...m,
          status: currentUser.status,
          custom_status: currentUser.custom_status,
          custom_activity: currentUser.custom_activity,
        };
      }
      if (m.status && m.status !== 'offline') return m;
      const live = liveUserMap.get(m.id);
      return live
        ? {
            ...m,
            status: live.status,
            custom_status: live.custom_status ?? m.custom_status,
            custom_activity: live.custom_activity ?? m.custom_activity,
          }
        : m;
    });
  }, [isGroupVariant, rawMembers, guilds, dmRooms, friends, currentUser]);
  const guildRoles = useMemo(() => {
    if (!activeGuild?.roles) return [];
    const seen = new Set<string>();
    const res: Role[] = [];
    for (const r of activeGuild.roles) {
      if (r && r.id && !seen.has(String(r.id))) {
        seen.add(String(r.id));
        res.push(r);
      }
    }
    return res;
  }, [activeGuild?.roles]);

  // Helper to get roles with live metadata from activeGuild.roles
  const getMemberLiveRoles = (member: User) => {
    return (member.roles || [])
      .map((r) => {
        const liveRole = guildRoles.find((gr) => String(gr.id) === String(r.id));
        return liveRole ? { ...r, ...liveRole } : null;
      })
      .filter((r): r is Role => r !== null);
  };

  // Helper to find a member's highest hoisted role
  const getMemberHighestHoistedRole = (member: User) => {
    const liveRoles = getMemberLiveRoles(member);
    const hoisted = liveRoles
      .filter((r) => r.name !== '@everyone' && Boolean(r.hoist))
      .sort((a, b) => a.position - b.position);
    return hoisted.length > 0 ? hoisted[0] : null;
  };

  const { onlineMembers, offlineMembers, hoistedGroups, generalOnlineMembers } = useMemo(() => {
    const online = members.filter((m) => {
      const isMe = m.id === currentUser?.id;
      const st = isMe && currentUser ? currentUser.status : m.status;
      return st && st !== 'offline';
    });

    const offline = members.filter((m) => {
      const isMe = m.id === currentUser?.id;
      const st = isMe && currentUser ? currentUser.status : m.status;
      return !st || st === 'offline';
    });

    const sortByName = (a: User, b: User) =>
      (a.display_name || a.username || '').localeCompare(b.display_name || b.username || '', undefined, {
        sensitivity: 'base',
      });

    if (isGroupVariant) {
      return {
        onlineMembers: [...online].sort(sortByName),
        offlineMembers: [...offline].sort(sortByName),
        hoistedGroups: [] as Array<{ role: typeof guildRoles[0]; members: User[] }>,
        generalOnlineMembers: [] as User[],
      };
    }

    const sortedHoistedRoles = [...guildRoles]
      .filter((r) => r.name !== '@everyone' && Boolean(r.hoist))
      .sort((a, b) => a.position - b.position);

    const groups: Array<{ role: typeof guildRoles[0]; members: User[] }> = sortedHoistedRoles
      .map((role) => {
        const roleMembers = online.filter((m) => {
          const highestHoisted = getMemberHighestHoistedRole(m);
          return highestHoisted && String(highestHoisted.id) === String(role.id);
        });
        return { role, members: roleMembers };
      })
      .filter((g) => g.members.length > 0);

    const hoistedMemberIds = new Set<string>();
    for (const group of groups) {
      for (const m of group.members) {
        hoistedMemberIds.add(String(m.id));
      }
    }

    const generalOnline = online.filter((m) => !hoistedMemberIds.has(String(m.id)));

    return {
      onlineMembers: online,
      offlineMembers: offline,
      hoistedGroups: groups,
      generalOnlineMembers: generalOnline,
    };
  }, [isGroupVariant, members, guildRoles, currentUser?.id, currentUser?.status]);

  if (!isGroupVariant && !activeGuild) return null;
  if (isGroupVariant && !group) return null;
  if (!isOpen && !isDragging) return null;

  const ownerId = isGroupVariant ? group?.owner_id : activeGuild?.owner_id;

  const renderMember = (member: User) => {
    const isMe = member.id === currentUser?.id;
    const status = isMe && currentUser ? currentUser.status : member.status;
    const isOwner = member.id === ownerId;
    const liveRoles = isGroupVariant ? [] : getMemberLiveRoles(member);
    const sortedRoles = liveRoles
      .filter((r) => r.name !== '@everyone')
      .sort((a, b) => a.position - b.position);
    const topRole = sortedRoles.length > 0 ? sortedRoles[0] : null;
    const isOffline = !status || status === 'offline';
    const isMuted = member.muted_until && new Date(member.muted_until) > new Date();

    const roleColor = topRole && topRole.color && topRole.color !== '#99aab5' && topRole.color !== '#99AAB5'
      ? topRole.color
      : null;

    return (
      <div
        key={member.id}
        onClick={(e) => {
          e.stopPropagation();
          const target = e.currentTarget;
          const rect = target.getBoundingClientRect();
          const sidebar = target.closest('[data-memberlist-sidebar="true"]');
          const sidebarRect = sidebar ? sidebar.getBoundingClientRect() : null;
          const sidebarLeft = sidebarRect ? sidebarRect.left : rect.left;
          onSelectUser?.(member, {
            x: sidebarLeft,
            y: rect.top,
            anchorRect: {
              left: sidebarLeft,
              top: rect.top,
              right: sidebarRect ? sidebarRect.right : rect.right,
              bottom: rect.bottom,
              width: rect.width,
              height: rect.height,
            },
            source: 'memberList',
          });
        }}
        onContextMenu={(e) => {
          const target = e.currentTarget;
          const rect = target.getBoundingClientRect();
          const sidebar = target.closest('[data-memberlist-sidebar="true"]');
          const sidebarRect = sidebar ? sidebar.getBoundingClientRect() : null;
          const sidebarLeft = sidebarRect ? sidebarRect.left : rect.left;
          handleUserContextMenu(e, member, {
            onOpenUserProfile: (u) => {
              onSelectUser?.(u, {
                x: sidebarLeft,
                y: rect.top,
                anchorRect: {
                  left: sidebarLeft,
                  top: rect.top,
                  right: sidebarRect ? sidebarRect.right : rect.right,
                  bottom: rect.bottom,
                  width: rect.width,
                  height: rect.height,
                },
                source: 'memberList',
              });
            },
            onOpenDM,
            contextType: isGroupVariant ? 'dm_group' : 'guild',
            groupId: isGroupVariant ? group?.id : undefined,
          });
        }}
        className={`flex items-center gap-3 px-2 py-1.5 rounded-xl hover:bg-background-light/40 group cursor-pointer transition-all active:scale-[0.98] ${
          isOffline ? 'opacity-55 hover:opacity-100' : ''
        }`}
      >
        <UserAvatar
          user={member}
          size="sm"
          showStatus={true}
          status={status}
        />

        <div className="flex-1 min-w-0">
          <div className="flex items-center gap-1.5">
            <span
              className={`text-sm truncate font-medium group-hover:underline ${
                isOwner ? 'font-semibold' : ''
              } ${isOffline ? 'text-gray-400' : ''}`}
              style={
                !isOffline && roleColor
                  ? { color: roleColor }
                  : isOffline
                  ? { color: '#888888' }
                  : { color: '#E0E0E0' }
              }
            >
              {getFormattedUsername(member.display_name || member.username)}
            </span>
            {isOwner && (
              <span>
                <Crown className="w-3.5 h-3.5 text-amber-400 flex-shrink-0" />
              </span>
            )}
            {isMuted && (
              <span>
                <VolumeX className="w-3.5 h-3.5 text-dnd flex-shrink-0" />
              </span>
            )}
          </div>

          {/* Activity / Custom Status / Roles Badges */}
          {(() => {
            const isMemberMe = member.id === currentUser?.id;
            const targetMember = isMemberMe && currentUser ? currentUser : member;
            const showAct = isMemberMe
              ? currentUser.show_activity_status !== false
              : member.status !== 'offline' && member.show_activity_status !== false;

            if (showAct) {
              const activity = getUserActivity(targetMember, currentUser, guilds, guildVoiceStates);
              if (activity) {
                return (
                  <p
                    className={`text-[11px] font-medium truncate flex items-center gap-1 ${getActivityColorClass(
                      activity
                    )}`}
                  >
                    {activity.kind === 'call' ? (
                      <Volume2 className="w-3 h-3 flex-shrink-0 animate-pulse text-emerald-400" />
                    ) : activity.type === 'playing' ? (
                      <Gamepad2 className="w-3 h-3 flex-shrink-0" />
                    ) : activity.type === 'listening' ? (
                      <Music className="w-3 h-3 flex-shrink-0" />
                    ) : activity.type === 'watching' ? (
                      <Tv className="w-3 h-3 flex-shrink-0" />
                    ) : activity.type === 'streaming' ? (
                      <Radio className="w-3 h-3 flex-shrink-0" />
                    ) : (
                      <Sparkles className="w-3 h-3 flex-shrink-0" />
                    )}
                    <span className="truncate">
                      {activity.kind === 'call'
                        ? `Em chamada #${activity.name}`
                        : activity.type === 'playing'
                        ? `Jogando ${activity.name}`
                        : activity.type === 'listening'
                        ? `Ouvindo ${activity.name}`
                        : activity.type === 'watching'
                        ? `Assistindo ${activity.name}`
                        : activity.type === 'streaming'
                        ? `Transmitindo ${activity.name}`
                        : activity.name}
                    </span>
                  </p>
                );
              }
            }

            const isOfflineOrInvisible =
              !targetMember.status ||
              targetMember.status === 'offline' ||
              (targetMember.status as string) === 'invisible';

            if (!isOfflineOrInvisible && member.custom_status) {
              return <p className="text-[11px] text-gray-400 truncate">{member.custom_status}</p>;
            }
            return null;
          })()}
        </div>
      </div>
    );
  };

  const isCapacitor =
    typeof window !== 'undefined' &&
    (typeof (window as any).Capacitor !== 'undefined' &&
      ((window as any).Capacitor?.isNativePlatform?.() ||
        (window as any).Capacitor?.getPlatform?.() === 'android' ||
        (window as any).Capacitor?.getPlatform?.() === 'ios') ||
      window.matchMedia?.('(display-mode: standalone)')?.matches);

  return (
    <>
      {/* Mobile Backdrop */}
      {(isOpen || isDragging) && (
        <div
          style={{
            opacity: isDragging && dragProgress !== null && dragProgress !== undefined
              ? dragProgress * 0.7
              : isOpen
              ? 0.7
              : 0,
            transition: isDragging ? 'none' : 'opacity 0.25s ease',
          }}
          className="fixed inset-0 bg-black backdrop-blur-sm z-40 md:hidden"
          onClick={onClose}
        />
      )}

      {/* Member Sidebar / Drawer */}
      <div
        data-memberlist-sidebar="true"
        style={{
          width: typeof window !== 'undefined' && window.innerWidth < 768 ? '100vw' : `${memberListWidth}px`,
          transform: isDragging && dragOffset !== null && dragOffset !== undefined
            ? `translateX(${dragOffset}px)`
            : undefined,
          transition: isDragging ? 'none' : 'transform 0.25s cubic-bezier(0.16, 1, 0.3, 1)',
          paddingTop: isCapacitor && typeof window !== 'undefined' && window.innerWidth < 768 ? 'max(env(safe-area-inset-top, 0px), 28px)' : undefined,
        }}
        className={`fixed md:static inset-y-0 right-0 z-40 md:z-0 w-full md:w-64 bg-background-darker flex flex-col h-full border-l border-black/20 select-none p-3 overflow-y-auto chat-scrollbar shadow-2xl md:shadow-none md:relative flex-shrink-0 ${
          isDragging ? '' : isOpen ? 'translate-x-0' : 'translate-x-full md:translate-x-0'
        }`}
      >
        {/* Resizer Handle */}
        <SidebarResizer side="left" target="memberList" />
        {/* Mobile Header */}
        <div className="md:hidden flex-shrink-0 -mx-3 -mt-3 mb-3 bg-background-dark/95 backdrop-blur-sm border-b border-black/20 px-4 py-3 shadow-sm">
          {/* Top Row: Back button on left, Search & Pins on right */}
          <div className="flex items-center justify-between mb-2.5">
            <button
              onClick={onClose}
              className="text-gray-400 hover:text-white p-1.5 -ml-1.5 rounded-lg hover:bg-white/10 transition-colors cursor-pointer flex items-center gap-1"
              aria-label="Voltar para o chat"
            >
              <ArrowLeft className="w-6 h-6" />
            </button>

            <div className="flex items-center gap-1">
              {onOpenSearch && (
                <button
                  onClick={onOpenSearch}
                  className="p-2 rounded-lg text-gray-400 hover:text-gray-200 hover:bg-white/10 transition-colors cursor-pointer"
                  aria-label="Buscar no canal"
                >
                  <Search className="w-5 h-5" />
                </button>
              )}
              {onOpenPins && (
                <button
                  onClick={onOpenPins}
                  className="p-2 rounded-lg text-gray-400 hover:text-gray-200 hover:bg-white/10 transition-colors cursor-pointer"
                  aria-label="Mensagens Fixadas"
                >
                  <Pin className="w-5 h-5" />
                </button>
              )}
            </div>
          </div>

          {/* Channel / Group Name Header */}
          <div className="flex items-center gap-2">
            <Hash className="w-6 h-6 text-gray-400 flex-shrink-0" />
            <div className="min-w-0 flex-1">
              <h2 className="text-[17px] font-bold text-white truncate leading-tight">
                {isGroupVariant
                  ? group?.name || 'Membros do Grupo'
                  : activeChannel?.name || 'Membros do Servidor'}
              </h2>
              {!isGroupVariant && activeChannel?.topic ? (
                <p className="text-xs text-gray-400 truncate mt-0.5">{activeChannel.topic}</p>
              ) : (
                <p className="text-xs text-gray-400 truncate mt-0.5">Lista de Membros</p>
              )}
            </div>
          </div>
        </div>

        {/* Group Variant Header (Add Members) */}
        {isGroupVariant && (
          <div className="flex items-center justify-between px-2 pb-1 mb-2">
            <span className="text-xs font-bold uppercase tracking-wider text-gray-400">
              Membros ({members.length})
            </span>
            {onAddGroupMembers && members.length < 15 && (
              <button
                type="button"
                onClick={onAddGroupMembers}
                className="p-1 hover:bg-white/10 rounded-md text-gray-400 hover:text-white cursor-pointer transition-colors"
                aria-label="Adicionar membros ao grupo"
              >
                <Plus className="w-4 h-4" />
              </button>
            )}
          </div>
        )}

        {/* Hoisted Role Sections */}
        {!isGroupVariant && hoistedGroups.map((group) => (
          <div key={group.role.id} className="mb-4">
            <h3
              className="text-xs font-bold uppercase tracking-wider px-2 mb-2 flex items-center justify-between"
              style={{ color: group.role.color && group.role.color !== '#99aab5' && group.role.color !== '#99AAB5' ? group.role.color : '#949ba4' }}
            >
              <span className="truncate">{group.role.name}</span>
              <span className="text-[11px] opacity-75 font-mono">({group.members.length})</span>
            </h3>
            <div className="space-y-0.5">
              {group.members.map(renderMember)}
            </div>
          </div>
        ))}

        {/* Group Unified List (online alphabetically, then offline/invisible alphabetically, no dividers) */}
        {isGroupVariant && (
          <div className="space-y-0.5">
            {onlineMembers.map(renderMember)}
            {offlineMembers.map(renderMember)}
          </div>
        )}

        {/* General Online Section */}
        {!isGroupVariant && generalOnlineMembers.length > 0 && (
          <div className="mb-4">
            <h3 className="text-xs font-bold text-gray-400 uppercase tracking-wider px-2 mb-2 flex items-center justify-between">
              <span>DISPONÍVEL</span>
              <span className="text-[11px] text-gray-500 font-mono">({generalOnlineMembers.length})</span>
            </h3>
            <div className="space-y-0.5">
              {generalOnlineMembers.map(renderMember)}
            </div>
          </div>
        )}

        {/* Offline Section */}
        {!isGroupVariant && offlineMembers.length > 0 && (
          <div>
            <h3 className="text-xs font-bold text-gray-500 uppercase tracking-wider px-2 mb-2 flex items-center justify-between">
              <span>INDISPONÍVEL</span>
              <span className="text-[11px] text-gray-600 font-mono">({offlineMembers.length})</span>
            </h3>
            <div className="space-y-0.5 opacity-70">
              {offlineMembers.map(renderMember)}
            </div>
          </div>
        )}

        {footer && (
          <div className="mt-auto pt-3">
            {footer}
          </div>
        )}
      </div>

      {/* Context Menu Component */}
      <ContextMenu menu={menu} onClose={closeContextMenu} />
    </>
  );
};
