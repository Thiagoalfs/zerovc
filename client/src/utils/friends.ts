import { Friendship, User } from '../types';

/**
 * Resolves the other user in a friendship record given the current user's ID.
 */
export function resolveFriendUser(
  friendship: Friendship | null | undefined,
  currentUserId?: string | null
): User | undefined {
  if (!friendship) return undefined;
  if (currentUserId) {
    if (friendship.friend?.id === currentUserId) return friendship.user;
    if (friendship.user?.id === currentUserId) return friendship.friend;
  }
  return friendship.friend || friendship.user;
}

/**
 * Extracts a deduplicated list of friend User objects from friendship records,
 * excluding the current user.
 */
export function getUniqueFriendUsers(
  friends: Friendship[] | null | undefined,
  currentUserId?: string | null
): User[] {
  if (!friends?.length) return [];
  const unique = new Map<string, User>();
  for (const f of friends) {
    const other = resolveFriendUser(f, currentUserId);
    if (other?.id && other.id !== currentUserId && !unique.has(other.id)) {
      unique.set(other.id, other);
    }
  }
  return Array.from(unique.values());
}
