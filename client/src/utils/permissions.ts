import { Channel, Guild, Permissions, Role, User } from '../types';

export interface ResolvedMemberPermissions {
  isOwner: boolean;
  everyoneRole: Role | undefined;
  roles: Role[];
  permissions: number;
  highestPos: number;
}

/**
 * Resolves a member's effective guild roles, combined permission bitmask,
 * ownership status, and highest role hierarchy position (lower = higher rank, -1 for owner).
 */
export function resolveMemberPermissions(
  guild: Guild | null | undefined,
  targetUser: User | { id: string; roles?: Role[] } | null | undefined
): ResolvedMemberPermissions {
  if (!guild || !targetUser?.id) {
    return {
      isOwner: false,
      everyoneRole: undefined,
      roles: [],
      permissions: 0,
      highestPos: 999999,
    };
  }

  const targetIdLower = String(targetUser.id).toLowerCase();
  const isOwner = Boolean(
    guild.owner_id && targetIdLower === String(guild.owner_id).toLowerCase()
  );

  const member = guild.members?.find(
    (m) => String(m.id).toLowerCase() === targetIdLower
  );
  const rawRoles =
    member?.roles && member.roles.length > 0
      ? member.roles
      : (targetUser.roles || []);

  const everyoneRole = guild.roles?.find((r) => r.name === '@everyone');
  let permissions = Number(everyoneRole?.permissions || 0);

  const roles: Role[] = [];
  const seenRoleIds = new Set<string>();

  rawRoles.forEach((r: any) => {
    if (!r) return;
    const roleId = typeof r === 'string' ? r : r.id;
    if (roleId && seenRoleIds.has(String(roleId))) return;
    if (roleId) seenRoleIds.add(String(roleId));

    const liveRole = guild.roles?.find((gr) => String(gr.id) === String(roleId));
    const finalRole: Role = liveRole
      ? (typeof r === 'object' ? { ...r, ...liveRole, id: roleId } : { ...liveRole, id: roleId })
      : (typeof r === 'object' ? r : ({ id: roleId } as Role));

    roles.push(finalRole);
    permissions |= Number(finalRole.permissions || 0);
  });

  // Owner is always -1; @everyone is excluded so custom roles determine rank.
  let highestPos = isOwner ? -1 : 999999;
  if (!isOwner) {
    roles.forEach((r) => {
      if (!r || r.name === '@everyone') return;
      const pos = typeof r.position === 'number' ? r.position : 999999;
      if (pos < highestPos) {
        highestPos = pos;
      }
    });
  }

  return {
    isOwner,
    everyoneRole,
    roles,
    permissions,
    highestPos,
  };
}

/**
 * Evaluates whether a user has a specific permission flag in a guild channel,
 * combining guild role permissions, Administrator bypass, category overwrites, and channel overwrites.
 */
export function evaluateChannelPermission(
  ch: Channel | null | undefined,
  guild: Guild | null | undefined,
  currentUser: User | null | undefined,
  flag: number,
  defaultNoChannel?: boolean
): boolean {
  if (!guild || !currentUser) return false;
  if (!ch && defaultNoChannel !== undefined) return defaultNoChannel;

  const { isOwner, everyoneRole, roles: userRoles, permissions: userPerms } =
    resolveMemberPermissions(guild, currentUser);

  if (isOwner || (userPerms & Permissions.ADMINISTRATOR) !== 0) {
    return true;
  }

  let hasPerm: boolean;
  if (flag === Permissions.VIEW_CHANNEL && ch?.is_private) {
    hasPerm =
      ch.role_ids && ch.role_ids.length > 0
        ? userRoles.some((r) => ch.role_ids?.some((id) => String(id) === String(r?.id)))
        : false;
  } else {
    hasPerm = (userPerms & flag) !== 0;
  }

  const applyOverwrites = (targetCh: Channel | undefined, current: boolean): boolean => {
    if (!targetCh?.permission_overwrites?.length) return current;
    let result = current;

    if (everyoneRole) {
      const ow = targetCh.permission_overwrites.find(
        (o) => String(o.role_id) === String(everyoneRole.id)
      );
      if (ow) {
        if ((ow.deny & flag) !== 0) result = false;
        if ((ow.allow & flag) !== 0) result = true;
      }
    }

    let roleDeny = false;
    let roleAllow = false;
    userRoles.forEach((r) => {
      const roleId = r?.id;
      if (!roleId) return;
      if (everyoneRole && String(roleId) === String(everyoneRole.id)) return;
      const ow = targetCh.permission_overwrites?.find((o) => String(o.role_id) === String(roleId));
      if (ow) {
        if ((ow.deny & flag) !== 0) roleDeny = true;
        if ((ow.allow & flag) !== 0) roleAllow = true;
      }
    });

    if (roleDeny) result = false;
    if (roleAllow) result = true;

    return result;
  };

  if (ch?.category_id) {
    const categoryCh = (guild.channels || []).find(
      (c) => String(c.id) === String(ch.category_id)
    );
    hasPerm = applyOverwrites(categoryCh, hasPerm);
  }

  if (ch) {
    hasPerm = applyOverwrites(ch, hasPerm);
  }

  return hasPerm;
}
