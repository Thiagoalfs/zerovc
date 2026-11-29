import { create } from 'zustand';
import { DMRoom, DMMessage } from '../types';
import { api } from '../lib/api';
import { playMessageSound, speakText } from '../utils/audio';
import { isChatActiveNow } from '../utils/activeChat';
import { useAuthStore } from './authStore';
import { useSettingsStore } from './settingsStore';
import { useUploadStore } from './uploadStore';
import { messageCodec } from '../messaging/messageCodec';
import { keyRequestManager } from '../crypto/keyRequestManager';
import { resolveFirstUnreadMessageId } from '../utils/unread';
import { setCachedMessagesLRU, touchLruKey } from '../utils/lruMessageCache';
import { registerSessionReset } from './sessionReset';
import { emitNavHome } from '../lib/navigation';
import {
  applyDecodedToList,
  applyReactionToList,
  computeNextPinnedMessages,
  createTempUploadContext,
  decodeMessagesIntoMap,
  markTempMessageFailed,
  mergeIncomingMessage,
  prepareOutgoingPayload,
  replaceTempMessage,
  resolveReplyInfo,
  retryDecryptMessages as retryDecryptMessageList,
} from './conversationEngine';

const roomLruOrder: string[] = [];

interface DMState {
  rooms: DMRoom[];
  activeRoom: DMRoom | null;
  messages: DMMessage[];
  unreadRooms: Set<string>;
  roomUnreadCounts: Record<string, number>;
  firstUnreadMessageIdByRoom: Record<string, string | null>;
  messagesByRoom: Record<string, DMMessage[]>;
  pinnedMessagesByRoom: Record<string, DMMessage[]>;
  isLoadingPinned: Record<string, boolean>;
  hasMoreByRoom: Record<string, boolean>;
  fetchedRooms: Record<string, boolean>;
  isLoadingRooms: boolean;
  isLoadingMessages: boolean;
  isLoadingMoreMessages: boolean;

  fetchRooms: () => Promise<void>;
  selectRoom: (room: DMRoom) => Promise<void>;
  markRoomAsRead: (roomId: string) => void;
  clearUnreadDivider: (roomId: string) => void;
  loadMoreMessages: (roomId: string) => Promise<void>;
  fetchPinnedMessages: (roomId: string) => Promise<void>;
  openDMWithUser: (recipientId: string) => Promise<DMRoom>;
  closeRoom: (roomId: string) => Promise<void>;
  enableE2EE: (roomId: string) => Promise<void>;
  sendMessage: (content: string, attachments?: any[], replyToId?: string, isTTS?: boolean, file?: File | File[]) => Promise<void>;
  editMessage: (messageId: string, content: string) => Promise<void>;
  deleteMessage: (messageId: string) => Promise<void>;
  removeMessageFromStore: (messageId: string, roomId?: string) => void;
  toggleReaction: (messageId: string, emoji: string) => Promise<void>;
  togglePin: (messageId: string) => Promise<void>;
  addMessage: (message: DMMessage) => void;
  retryDecryptMessages: (roomId: string, sessionId?: string) => Promise<void>;
  handleDMReactionEvent: (data: { message_id: string; dm_room_id: string; user_id: string; emoji: string; is_add: boolean }) => void;
  handlePinEvent: (data: { message_id: string; room_id: string; is_pinned: boolean }) => void;
  handleDMMessageUpdateEvent: (message: DMMessage) => void;
  handleDMMessageDeleteEvent: (data: { message_id?: string; id?: string; room_id?: string; dm_room_id?: string }) => void;
}

export const useDMStore = create<DMState>((set, get) => ({
  rooms: [],
  activeRoom: null,
  messages: [],
  unreadRooms: new Set(),
  roomUnreadCounts: {},
  firstUnreadMessageIdByRoom: {},
  messagesByRoom: {},
  pinnedMessagesByRoom: {},
  isLoadingPinned: {},
  hasMoreByRoom: {},
  fetchedRooms: {},
  isLoadingRooms: false,
  isLoadingMessages: false,
  isLoadingMoreMessages: false,

  fetchRooms: async () => {
    set({ isLoadingRooms: true });
    try {
      const rooms = await api.dms.listRooms();
      const sortedRooms = [...rooms].sort((a, b) => {
        const aTime = a.last_message?.created_at ? new Date(a.last_message.created_at).getTime() : new Date(a.created_at).getTime();
        const bTime = b.last_message?.created_at ? new Date(b.last_message.created_at).getTime() : new Date(b.created_at).getTime();
        return bTime - aTime;
      });
      set({ rooms: sortedRooms, isLoadingRooms: false });
    } catch (err) {
      console.error('Failed to fetch DM rooms:', err);
      set({ isLoadingRooms: false });
    }
  },

  selectRoom: async (room: DMRoom) => {
    try {
      localStorage.setItem('zerovc_last_dm_target', `/@me/${room.id}`);
    } catch {}

    const cachedMessages = get().messagesByRoom[room.id];
    if (cachedMessages) {
      touchLruKey(roomLruOrder, room.id);
    }
    const hasFetched = Boolean(get().fetchedRooms[room.id]);

    set((state) => {
      const wasUnread = state.unreadRooms.has(room.id);
      const unread = new Set(state.unreadRooms);
      const counts = { ...state.roomUnreadCounts };
      const nextFirstUnread = { ...state.firstUnreadMessageIdByRoom };
      if (!wasUnread) {
        unread.delete(room.id);
        delete counts[room.id];
        nextFirstUnread[room.id] = null;
      } else if (cachedMessages && cachedMessages.length > 0 && !nextFirstUnread[room.id]) {
        nextFirstUnread[room.id] = resolveFirstUnreadMessageId(
          cachedMessages,
          null,
          state.roomUnreadCounts[room.id] || 0
        );
      }

      return {
        activeRoom: room,
        messages: cachedMessages || [],
        unreadRooms: unread,
        roomUnreadCounts: counts,
        firstUnreadMessageIdByRoom: nextFirstUnread,
        isLoadingMessages: !hasFetched && !cachedMessages,
      };
    });

    if (!hasFetched || !cachedMessages) {
      try {
        const messages = await api.dms.getMessages(room.id, 50);
        set((state) => {
          const existing = state.messagesByRoom[room.id] || [];
          const fetchedIds = new Set(messages.map((m) => m.id));
          const newerWs = existing.filter((m) => !fetchedIds.has(m.id));
          const merged = newerWs.length > 0 ? [...messages, ...newerWs] : messages;

          const unread = new Set(state.unreadRooms);
          const counts = { ...state.roomUnreadCounts };
          const nextFirstUnread = { ...state.firstUnreadMessageIdByRoom };
          if (unread.has(room.id) && !nextFirstUnread[room.id]) {
            const resolved = resolveFirstUnreadMessageId(
              merged,
              null,
              counts[room.id] || 0
            );
            nextFirstUnread[room.id] = resolved;
            if (!resolved) {
              unread.delete(room.id);
              delete counts[room.id];
            }
          }
          const lru = setCachedMessagesLRU(
            state.messagesByRoom,
            roomLruOrder,
            room.id,
            merged,
            { ...state.fetchedRooms, [room.id]: true }
          );
          return {
            messages: state.activeRoom?.id === room.id ? merged : state.messages,
            messagesByRoom: lru.cache,
            fetchedRooms: lru.fetched!,
            hasMoreByRoom: {
              ...state.hasMoreByRoom,
              [room.id]: messages.length === 50,
            },
            unreadRooms: unread,
            roomUnreadCounts: counts,
            firstUnreadMessageIdByRoom: nextFirstUnread,
            isLoadingMessages: false,
          };
        });

        // Asynchronously decode encrypted messages
        decodeMessagesIntoMap(messages).then((decMap) => {
          if (decMap.size === 0) return;
          set((state) => ({
            messages: state.activeRoom?.id === room.id ? applyDecodedToList(state.messages, decMap) : state.messages,
            messagesByRoom: {
              ...state.messagesByRoom,
              [room.id]: applyDecodedToList(state.messagesByRoom[room.id] || [], decMap),
            },
          }));
        }).catch(() => {});
      } catch (err) {
        console.error('Failed to fetch DM messages:', err);
        set({ isLoadingMessages: false });
      }
    }
  },

  markRoomAsRead: (roomId: string) => {
    set((state) => {
      const unread = new Set(state.unreadRooms);
      unread.delete(roomId);
      const counts = { ...state.roomUnreadCounts };
      delete counts[roomId];
      const nextFirstUnread = { ...state.firstUnreadMessageIdByRoom };
      nextFirstUnread[roomId] = null;
      return {
        unreadRooms: unread,
        roomUnreadCounts: counts,
        firstUnreadMessageIdByRoom: nextFirstUnread,
      };
    });
  },

  clearUnreadDivider: (roomId: string) => {
    set((state) => ({
      firstUnreadMessageIdByRoom: {
        ...state.firstUnreadMessageIdByRoom,
        [roomId]: null,
      },
    }));
  },

  loadMoreMessages: async (roomId: string) => {
    const state = get();
    if (state.isLoadingMoreMessages || state.hasMoreByRoom[roomId] === false) return;

    const currentRoomMessages = state.messagesByRoom[roomId] || state.messages;
    if (currentRoomMessages.length === 0) return;

    const oldestMessage = currentRoomMessages.find((m) => !m.id.startsWith('temp-')) || currentRoomMessages[0];
    set({ isLoadingMoreMessages: true });

    try {
      const olderMessages = await api.dms.getMessages(roomId, 50, oldestMessage.created_at || oldestMessage.id);
      const hasMore = olderMessages.length === 50;

      const existingIds = new Set(currentRoomMessages.map((m) => m.id));
      const uniqueOlder = olderMessages.filter((m) => !existingIds.has(m.id));
      const combined = [...uniqueOlder, ...currentRoomMessages];

      set((curr) => {
        const lru = setCachedMessagesLRU(
          curr.messagesByRoom,
          roomLruOrder,
          roomId,
          combined,
          curr.fetchedRooms,
          curr.activeRoom?.id
        );
        return {
          messages: curr.activeRoom?.id === roomId ? combined : curr.messages,
          messagesByRoom: lru.cache,
          ...(lru.fetched ? { fetchedRooms: lru.fetched } : {}),
          hasMoreByRoom: {
            ...curr.hasMoreByRoom,
            [roomId]: hasMore,
          },
          isLoadingMoreMessages: false,
        };
      });
    } catch (err) {
      console.error('Failed to load older DM messages:', err);
      set({ isLoadingMoreMessages: false });
    }
  },

  openDMWithUser: async (recipientId: string) => {
    const room = await api.dms.createOrGet(recipientId);
    const normalizedRoom = {
      ...room,
      e2ee_enabled: room.e2ee_enabled !== undefined ? room.e2ee_enabled : true,
      rotation_epoch: room.rotation_epoch || 1,
    };
    set((state) => {
      const exists = state.rooms.some((r) => r.id === normalizedRoom.id);
      return {
        rooms: exists
          ? state.rooms.map((r) => (r.id === normalizedRoom.id ? { ...r, ...normalizedRoom } : r))
          : [normalizedRoom, ...state.rooms],
      };
    });
    await get().selectRoom(normalizedRoom);
    return normalizedRoom;
  },

  closeRoom: async (roomId: string) => {
    try {
      const saved = localStorage.getItem('zerovc_last_dm_target');
      if (saved === `/@me/${roomId}`) {
        localStorage.removeItem('zerovc_last_dm_target');
      }
    } catch {}

    const wasActive = get().activeRoom?.id === roomId;

    set((state) => {
      const newRooms = state.rooms.filter((r) => r.id !== roomId);
      const isCurActive = state.activeRoom?.id === roomId;
      const unread = new Set(state.unreadRooms);
      unread.delete(roomId);
      const counts = { ...state.roomUnreadCounts };
      delete counts[roomId];

      return {
        rooms: newRooms,
        activeRoom: isCurActive ? null : state.activeRoom,
        unreadRooms: unread,
        roomUnreadCounts: counts,
      };
    });

    if (wasActive) {
      emitNavHome('friends');
    }

    try {
      await api.dms.closeRoom(roomId);
    } catch (err) {
      console.error('Failed to close DM room:', err);
    }
  },

  enableE2EE: async (roomId: string) => {
    const res = await api.e2ee.enableDME2EE(roomId);
    set((state) => ({
      rooms: state.rooms.map((r) =>
        r.id === roomId ? { ...r, e2ee_enabled: true, rotation_epoch: res.rotation_epoch || 1 } : r
      ),
      activeRoom:
        state.activeRoom?.id === roomId
          ? { ...state.activeRoom, e2ee_enabled: true, rotation_epoch: res.rotation_epoch || 1 }
          : state.activeRoom,
    }));
  },

  sendMessage: async (content: string, attachments?: any[], replyToId?: string, isTTS?: boolean, file?: File | File[]) => {
    const { activeRoom, messages } = get();
    if (!activeRoom) return;
    const currentUser = useAuthStore.getState().user;
    if (!currentUser) return;

    const replyInfo = resolveReplyInfo(messages, replyToId);
    const { tempId, filesToUpload, totalSize, displayName, abortController } = createTempUploadContext(
      file,
      (id) => get().removeMessageFromStore(id, activeRoom.id)
    );

    const tempMsg: DMMessage = {
      id: tempId,
      tempId,
      dm_room_id: activeRoom.id,
      author_id: currentUser.id,
      author: currentUser,
      content,
      attachments: attachments || [],
      reply_to_id: replyToId,
      reply_to: replyInfo,
      reactions: [],
      is_pinned: false,
      is_tts: Boolean(isTTS),
      encrypted: Boolean(activeRoom.e2ee_enabled),
      decryption_status: activeRoom.e2ee_enabled ? 'decrypted' : 'plaintext',
      status: 'sending',
      uploadingFile: filesToUpload.length > 0
        ? {
            name: displayName,
            size: totalSize,
          }
        : undefined,
      created_at: new Date().toISOString(),
    };

    // 1. Instantly append optimistically
    set((state) => {
      if (state.activeRoom?.id !== activeRoom.id) return state;
      const roomMsgs = state.messagesByRoom[activeRoom.id] || [];
      const lru = setCachedMessagesLRU(
        state.messagesByRoom,
        roomLruOrder,
        activeRoom.id,
        [...roomMsgs, tempMsg],
        state.fetchedRooms
      );
      return {
        messages: [...state.messages, tempMsg],
        messagesByRoom: lru.cache,
        ...(lru.fetched ? { fetchedRooms: lru.fetched } : {}),
        firstUnreadMessageIdByRoom: {
          ...state.firstUnreadMessageIdByRoom,
          [activeRoom.id]: null,
        },
      };
    });

    try {
      const { finalContent, e2eePayload, clientMsgId } = await prepareOutgoingPayload({
        conversationId: activeRoom.id,
        conversationType: 'dm',
        e2eeEnabled: activeRoom.e2ee_enabled,
        rotationEpoch: activeRoom.rotation_epoch,
        content,
        attachments,
        replyToId,
        tempId,
        filesToUpload,
        abortController,
        currentUserId: currentUser.id,
      });

      const confirmedMsg = await api.dms.sendMessage(activeRoom.id, {
        content: e2eePayload ? '' : finalContent,
        attachments: e2eePayload ? [] : attachments,
        reply_to_id: replyToId,
        is_tts: Boolean(isTTS),
        message_id: clientMsgId,
        ...(e2eePayload || {}),
      });
      const readyMsg: DMMessage = {
        ...confirmedMsg,
        content: finalContent,
        attachments: attachments || [],
        decryption_status: e2eePayload ? 'decrypted' : 'plaintext',
        status: 'sent',
        tempId,
      };

      set((state) => {
        const nextByRoom = { ...state.messagesByRoom };
        if (nextByRoom[activeRoom.id]) {
          nextByRoom[activeRoom.id] = replaceTempMessage(nextByRoom[activeRoom.id], confirmedMsg.id, tempId, readyMsg);
        }

        const nextRooms = [...state.rooms];
        const roomIdx = nextRooms.findIndex((r) => r.id === activeRoom.id);
        if (roomIdx !== -1) {
          const updatedRoom = { ...nextRooms[roomIdx], last_message: readyMsg };
          nextRooms.splice(roomIdx, 1);
          nextRooms.unshift(updatedRoom);
        }

        return {
          rooms: nextRooms,
          messages:
            state.activeRoom?.id === activeRoom.id
              ? replaceTempMessage(state.messages, confirmedMsg.id, tempId, readyMsg)
              : state.messages,
          messagesByRoom: nextByRoom,
        };
      });
    } catch (err: any) {
      if (file) {
        useUploadStore.getState().removeUpload(tempId);
        if (abortController?.signal.aborted) {
          get().removeMessageFromStore(tempId, activeRoom.id);
          return;
        }
      }
      console.error('Failed to send DM message:', err);
      set((state) => {
        const errMsg = err.message || 'Falha ao enviar';
        const nextByRoom = { ...state.messagesByRoom };
        if (nextByRoom[activeRoom.id]) {
          nextByRoom[activeRoom.id] = markTempMessageFailed(nextByRoom[activeRoom.id], tempId, errMsg);
        }

        return {
          messages:
            state.activeRoom?.id === activeRoom.id
              ? markTempMessageFailed(state.messages, tempId, errMsg)
              : state.messages,
          messagesByRoom: nextByRoom,
        };
      });
      throw err;
    }
  },

  toggleReaction: async (messageId: string, emoji: string) => {
    const { activeRoom, messages } = get();
    if (!activeRoom) return;
    const currentUser = useAuthStore.getState().user;
    if (!currentUser) return;

    const msg = messages.find((m) => m.id === messageId);
    const existing = msg?.reactions?.find((r) => r.emoji === emoji);
    const hasReacted = existing?.user_ids.includes(currentUser.id);

    if (hasReacted) {
      await api.dms.removeReaction(activeRoom.id, messageId, emoji);
    } else {
      await api.dms.addReaction(activeRoom.id, messageId, emoji);
    }
  },

  addMessage: (message: DMMessage) => {
    const currentUser = useAuthStore.getState().user;
    let shouldFetchRooms = false;
    set((state) => {
      const roomMsgs = state.messagesByRoom[message.dm_room_id] || [];
      const updatedRoomMsgs = mergeIncomingMessage(roomMsgs, message);

      const lru = setCachedMessagesLRU(
        state.messagesByRoom,
        roomLruOrder,
        message.dm_room_id,
        updatedRoomMsgs,
        state.fetchedRooms,
        state.activeRoom?.id
      );
      const nextMessagesByRoom = lru.cache;
      const nextFetchedRooms = lru.fetched || state.fetchedRooms;

      // Reorder rooms: move this room to top and update last_message
      const nextRooms = [...state.rooms];
      const roomIdx = nextRooms.findIndex((r) => r.id === message.dm_room_id);
      if (roomIdx !== -1) {
        const updatedRoom = { ...nextRooms[roomIdx], last_message: message };
        nextRooms.splice(roomIdx, 1);
        nextRooms.unshift(updatedRoom);
      } else {
        shouldFetchRooms = true;
      }

      const isCurrentActive = state.activeRoom?.id === message.dm_room_id;
      const isViewingThisDM = isChatActiveNow('dm', message.dm_room_id);
      const nextMessages = isCurrentActive ? mergeIncomingMessage(state.messages, message) : state.messages;

      if (isViewingThisDM) {
        if (message.author_id !== currentUser?.id) {
          playMessageSound(false);
        }

        const shouldPlayTTS = (message.is_tts || useSettingsStore.getState().textToSpeechEnabled) && Boolean(message.content);
        if (shouldPlayTTS) {
          speakText(message.content, message.author?.display_name || message.author?.username);
        }
        return {
          rooms: nextRooms,
          messages: nextMessages,
          messagesByRoom: nextMessagesByRoom,
          fetchedRooms: nextFetchedRooms,
        };
      } else {
        const unread = new Set(state.unreadRooms);
        unread.add(message.dm_room_id);
        const counts = { ...state.roomUnreadCounts };
        if (message.author_id !== currentUser?.id) {
          counts[message.dm_room_id] = (counts[message.dm_room_id] || 0) + 1;
        }
        playMessageSound(false);

        const nextFirstUnread = { ...state.firstUnreadMessageIdByRoom };
        if (!nextFirstUnread[message.dm_room_id]) {
          nextFirstUnread[message.dm_room_id] = message.id;
        }

        return {
          rooms: nextRooms,
          messages: nextMessages,
          unreadRooms: unread,
          roomUnreadCounts: counts,
          messagesByRoom: nextMessagesByRoom,
          fetchedRooms: nextFetchedRooms,
          firstUnreadMessageIdByRoom: nextFirstUnread,
        };
      }
    });

    if (shouldFetchRooms) {
      void get().fetchRooms();
    }

    if (message.encrypted) {
      messageCodec.decodeMessage(message).then((decoded) => {
        const decMap = new Map([[decoded.id, decoded]]);
        set((state) => ({
          messages: state.activeRoom?.id === message.dm_room_id ? applyDecodedToList(state.messages, decMap) : state.messages,
          messagesByRoom: {
            ...state.messagesByRoom,
            [message.dm_room_id]: applyDecodedToList(state.messagesByRoom[message.dm_room_id] || [], decMap),
          },
        }));
      }).catch(() => {});
    }
  },

  retryDecryptMessages: async (roomId: string, sessionId?: string) => {
    const state = get();
    const roomMsgs = state.messagesByRoom[roomId] || (state.activeRoom?.id === roomId ? state.messages : []);
    await retryDecryptMessageList(roomMsgs, sessionId, (decMap) => {
      set((s) => ({
        messages: s.activeRoom?.id === roomId ? applyDecodedToList(s.messages, decMap) : s.messages,
        messagesByRoom: {
          ...s.messagesByRoom,
          [roomId]: applyDecodedToList(s.messagesByRoom[roomId] || [], decMap),
        },
      }));
    });
  },

  handleDMReactionEvent: ({ message_id, dm_room_id, user_id, emoji, is_add }) => {
    set((state) => {
      const nextMessagesByRoom = { ...state.messagesByRoom };
      if (nextMessagesByRoom[dm_room_id]) {
        nextMessagesByRoom[dm_room_id] = applyReactionToList(nextMessagesByRoom[dm_room_id], message_id, user_id, emoji, is_add);
      }

      return {
        messages: state.activeRoom?.id === dm_room_id ? applyReactionToList(state.messages, message_id, user_id, emoji, is_add) : state.messages,
        messagesByRoom: nextMessagesByRoom,
      };
    });
  },

  fetchPinnedMessages: async (roomId: string) => {
    set((state) => ({
      isLoadingPinned: { ...state.isLoadingPinned, [roomId]: true },
    }));
    try {
      const pins = await api.dms.getPinnedMessages(roomId);
      set((state) => ({
        pinnedMessagesByRoom: {
          ...state.pinnedMessagesByRoom,
          [roomId]: pins,
        },
        isLoadingPinned: { ...state.isLoadingPinned, [roomId]: false },
      }));
    } catch (err) {
      console.error('Failed to fetch pinned DM messages:', err);
      set((state) => ({
        isLoadingPinned: { ...state.isLoadingPinned, [roomId]: false },
      }));
    }
  },

  togglePin: async (messageId: string) => {
    const { activeRoom } = get();
    if (!activeRoom) return;
    await api.dms.togglePin(activeRoom.id, messageId);
  },

  handlePinEvent: ({ message_id, room_id, is_pinned }) => {
    let shouldFetchPinned = false;
    set((state) => {
      const updateMsgList = (list: DMMessage[]) =>
        list.map((m) => (m.id === message_id ? { ...m, is_pinned } : m));

      const nextMessagesByRoom = { ...state.messagesByRoom };
      if (nextMessagesByRoom[room_id]) {
        nextMessagesByRoom[room_id] = updateMsgList(nextMessagesByRoom[room_id]);
      }

      const { nextPinned, shouldFetch } = computeNextPinnedMessages(
        state.pinnedMessagesByRoom[room_id] || [],
        message_id,
        is_pinned,
        () =>
          state.messagesByRoom[room_id]?.find((m) => m.id === message_id) ||
          (state.activeRoom?.id === room_id ? state.messages.find((m) => m.id === message_id) : undefined)
      );
      if (shouldFetch) shouldFetchPinned = true;

      return {
        messages: state.activeRoom?.id === room_id ? updateMsgList(state.messages) : state.messages,
        messagesByRoom: nextMessagesByRoom,
        pinnedMessagesByRoom: {
          ...state.pinnedMessagesByRoom,
          [room_id]: nextPinned,
        },
      };
    });
    if (shouldFetchPinned) {
      void get().fetchPinnedMessages(room_id);
    }
  },

  editMessage: async (messageId: string, content: string) => {
    const { activeRoom } = get();
    if (!activeRoom) return;
    const updated = await api.dms.updateMessage(activeRoom.id, messageId, { content });
    get().handleDMMessageUpdateEvent(updated);
  },

  deleteMessage: async (messageId: string) => {
    const { activeRoom } = get();
    if (!activeRoom) return;
    await api.dms.deleteMessage(activeRoom.id, messageId);
    get().handleDMMessageDeleteEvent({ message_id: messageId, room_id: activeRoom.id });
  },

  removeMessageFromStore: (messageId: string, roomId?: string) => {
    get().handleDMMessageDeleteEvent({ message_id: messageId, room_id: roomId });
  },

  handleDMMessageUpdateEvent: (message: DMMessage) => {
    set((state) => {
      const updateMsgList = (list: DMMessage[]) =>
        list.map((m) => (m.id === message.id ? { ...m, ...message, is_edited: true } : m));

      const nextByRoom = { ...state.messagesByRoom };
      if (nextByRoom[message.dm_room_id]) {
        nextByRoom[message.dm_room_id] = updateMsgList(nextByRoom[message.dm_room_id]);
      }

      return {
        messages: state.activeRoom?.id === message.dm_room_id ? updateMsgList(state.messages) : state.messages,
        messagesByRoom: nextByRoom,
      };
    });
  },

  handleDMMessageDeleteEvent: (data: { message_id?: string; id?: string; room_id?: string; dm_room_id?: string }) => {
    const msgId = data.message_id || data.id;
    if (!msgId) return;
    const roomId = data.room_id || data.dm_room_id || get().activeRoom?.id;

    set((state) => {
      const removeMsg = (list: DMMessage[]) => list.filter((m) => m.id !== msgId && m.tempId !== msgId);

      const nextByRoom = { ...state.messagesByRoom };
      if (roomId && nextByRoom[roomId]) {
        nextByRoom[roomId] = removeMsg(nextByRoom[roomId]);
      } else {
        for (const rId in nextByRoom) {
          nextByRoom[rId] = removeMsg(nextByRoom[rId]);
        }
      }

      const nextPinnedByRoom = { ...state.pinnedMessagesByRoom };
      if (roomId && nextPinnedByRoom[roomId]) {
        nextPinnedByRoom[roomId] = removeMsg(nextPinnedByRoom[roomId]);
      }

      return {
        messages: removeMsg(state.messages),
        messagesByRoom: nextByRoom,
        pinnedMessagesByRoom: nextPinnedByRoom,
      };
    });
  },
}));

// Retroactive decryption listener for imported Megolm sessions
keyRequestManager.onSessionImported((conversationId, sessionId) => {
  void useDMStore.getState().retryDecryptMessages(conversationId, sessionId);
});

registerSessionReset(() => {
  roomLruOrder.length = 0;
  useDMStore.setState({
    rooms: [],
    activeRoom: null,
    messages: [],
    unreadRooms: new Set(),
    roomUnreadCounts: {},
    firstUnreadMessageIdByRoom: {},
    messagesByRoom: {},
    pinnedMessagesByRoom: {},
    isLoadingPinned: {},
    hasMoreByRoom: {},
    fetchedRooms: {},
    isLoadingRooms: false,
    isLoadingMessages: false,
    isLoadingMoreMessages: false,
  });
});

