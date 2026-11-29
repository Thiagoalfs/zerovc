import { useCallback, useEffect, useMemo, useState } from 'react';
import { useAuthStore } from '../stores/authStore';
import { useGuildStore } from '../stores/guildStore';
import { useDMStore } from '../stores/dmStore';
import { useDMGroupStore } from '../stores/dmGroupStore';
import { getActiveChat, setActiveChat } from '../utils/activeChat';

export type ConversationHeaderType = 'channel' | 'dm' | 'group';

export function useConversationHeaderState(
  type: ConversationHeaderType,
  id: string | null | undefined
) {
  const currentUserId = useAuthStore((s) => s.user?.id);
  const typingUsers = useGuildStore((s) => s.typingUsers);

  const [searchQuery, setSearchQuery] = useState('');
  const [appliedSearchQuery, setAppliedSearchQuery] = useState('');
  const [showPinnedOnly, setShowPinnedOnly] = useState(false);

  useEffect(() => {
    if (!showPinnedOnly || !id) return;
    if (type === 'channel') {
      void useGuildStore.getState().fetchPinnedMessages(id);
    } else if (type === 'dm') {
      void useDMStore.getState().fetchPinnedMessages(id);
    } else {
      void useDMGroupStore.getState().fetchPinnedMessages(id);
    }
  }, [showPinnedOnly, type, id]);

  useEffect(() => {
    if (id) {
      setActiveChat(type, id);
    }
    return () => {
      const cur = getActiveChat();
      if (cur.type === type && cur.id === id) {
        setActiveChat('none', null);
      }
    };
  }, [type, id]);

  const typingUserIds = useMemo(() => {
    if (!id) return [];
    return Array.from(typingUsers.get(id) || []).filter((uid) => uid !== currentUserId);
  }, [typingUsers, id, currentUserId]);

  const clearSearch = useCallback(() => {
    setSearchQuery('');
    setAppliedSearchQuery('');
  }, []);

  const clearPinnedOnly = useCallback(() => {
    setShowPinnedOnly(false);
  }, []);

  const togglePinnedOnly = useCallback(() => {
    setShowPinnedOnly((prev) => !prev);
  }, []);

  return {
    searchQuery,
    setSearchQuery,
    appliedSearchQuery,
    setAppliedSearchQuery,
    clearSearch,
    showPinnedOnly,
    setShowPinnedOnly,
    clearPinnedOnly,
    togglePinnedOnly,
    typingUserIds,
  };
}
