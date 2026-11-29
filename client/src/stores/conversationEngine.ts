import { BaseMessage, MessageReplyInfo } from '../types';
import { api, uploadAttachmentFiles } from '../lib/api';
import { useUploadStore } from './uploadStore';
import { messageCodec, DecodedMessageResult } from '../messaging/messageCodec';
import { deviceManager } from '../crypto/deviceManager';

export type ConversationType = 'dm' | 'dm_group' | 'channel';

export interface E2EEOutgoingPayload {
  encrypted: true;
  e2ee_ciphertext: string;
  e2ee_meta: any;
}

export function resolveReplyInfo<T extends BaseMessage>(
  messages: T[],
  replyToId?: string
): MessageReplyInfo | undefined {
  if (!replyToId) return undefined;
  const parentMsg = messages.find((m) => m.id === replyToId);
  if (!parentMsg) return undefined;
  return {
    id: parentMsg.id,
    author: parentMsg.author,
    content: parentMsg.content,
  };
}

export function createTempUploadContext(
  file: File | File[] | undefined,
  onCancel: (tempId: string) => void
): {
  tempId: string;
  filesToUpload: File[];
  totalSize: number;
  displayName: string;
  abortController: AbortController | null;
} {
  const tempId = `temp-${Date.now()}-${Math.random().toString(36).substring(2, 8)}`;
  const filesToUpload = Array.isArray(file) ? file : file ? [file] : [];
  const totalSize = filesToUpload.reduce((sum, f) => sum + f.size, 0);
  const displayName =
    filesToUpload.length > 1 ? `${filesToUpload.length} arquivos` : filesToUpload[0]?.name || '';
  const abortController = filesToUpload.length > 0 ? new AbortController() : null;

  if (filesToUpload.length > 0 && abortController) {
    useUploadStore.getState().startUpload({
      id: tempId,
      fileName: displayName,
      fileSize: totalSize,
      progress: 0,
      abortController,
      onCancel: () => onCancel(tempId),
    });
  }

  return { tempId, filesToUpload, totalSize, displayName, abortController };
}

export async function prepareOutgoingPayload(params: {
  conversationId: string;
  conversationType: ConversationType;
  e2eeEnabled?: boolean;
  rotationEpoch?: number;
  content: string;
  attachments?: any[];
  replyToId?: string;
  tempId: string;
  filesToUpload: File[];
  abortController: AbortController | null;
  currentUserId: string;
}): Promise<{
  finalContent: string;
  e2eePayload: E2EEOutgoingPayload | null;
  clientMsgId: string;
}> {
  const {
    conversationId,
    conversationType,
    e2eeEnabled,
    rotationEpoch,
    content,
    attachments,
    replyToId,
    tempId,
    filesToUpload,
    abortController,
    currentUserId,
  } = params;

  let finalContent = content;
  let e2eePayload: E2EEOutgoingPayload | null = null;
  const clientMsgId =
    typeof crypto !== 'undefined' && crypto.randomUUID
      ? crypto.randomUUID()
      : `msg-${Date.now()}-${Math.random().toString(36).substring(2, 9)}`;

  if (filesToUpload.length > 0 && abortController) {
    const urls = await uploadAttachmentFiles(filesToUpload, abortController.signal, (percent) => {
      useUploadStore.getState().updateProgress(tempId, percent);
    });
    useUploadStore.getState().removeUpload(tempId);
    const joinedUrls = urls.join('\n');
    finalContent = finalContent ? `${finalContent}\n${joinedUrls}` : joinedUrls;
  }

  if (e2eeEnabled) {
    let myDeviceId =
      deviceManager.getDeviceId() ||
      (typeof localStorage !== 'undefined' ? localStorage.getItem('zerovc_device_id') : '') ||
      '';
    if (!myDeviceId || myDeviceId === 'my_device') {
      try {
        if (currentUserId) {
          myDeviceId = await deviceManager.ensureRegistered(currentUserId, api.e2ee);
        }
      } catch {}
    }

    let rosterDevices: any[] = [];
    if (conversationType === 'channel') {
      try {
        const audienceRes = await api.e2ee.getChannelAudience(conversationId);
        if (audienceRes && Array.isArray(audienceRes.devices)) {
          rosterDevices = audienceRes.devices;
        }
      } catch {
        try {
          const rosterRes = await api.e2ee.getLatestRoster(conversationId);
          if (rosterRes && Array.isArray(rosterRes.devices)) {
            rosterDevices = rosterRes.devices;
          }
        } catch {}
      }
    } else {
      try {
        const rosterRes = await api.e2ee.getLatestRoster(conversationId);
        if (rosterRes && Array.isArray(rosterRes.devices)) {
          rosterDevices = rosterRes.devices;
        }
      } catch {}
    }

    const encoded = await messageCodec.encodeMessage({
      conversationId,
      conversationType,
      currentEpoch: rotationEpoch || 1,
      envelope: {
        v: 1,
        body: finalContent,
        reply_to: replyToId,
        attachments: attachments || [],
      },
      senderDeviceId: myDeviceId,
      rosterDevices,
    });

    e2eePayload = {
      encrypted: true,
      e2ee_ciphertext: encoded.e2ee_ciphertext,
      e2ee_meta: encoded.e2ee_meta,
    };
  }

  return { finalContent, e2eePayload, clientMsgId };
}

export function replaceTempMessage<T extends BaseMessage>(
  list: T[],
  confirmedId: string,
  tempId: string,
  readyMsg: T
): T[] {
  const confirmedIdx = list.findIndex((m) => m.id === confirmedId);
  const tempIdx = list.findIndex((m) => m.id === tempId || m.tempId === tempId);

  if (confirmedIdx !== -1) {
    const copy = [...list];
    copy[confirmedIdx] = { ...copy[confirmedIdx], ...readyMsg, status: 'sent' };
    if (tempIdx !== -1 && tempIdx !== confirmedIdx) {
      copy.splice(tempIdx, 1);
    }
    return copy;
  }

  if (tempIdx !== -1) {
    const copy = [...list];
    copy[tempIdx] = readyMsg;
    return copy;
  }

  return [...list, readyMsg];
}

export function markTempMessageFailed<T extends BaseMessage>(
  list: T[],
  tempId: string,
  errorMessage: string
): T[] {
  return list.map((m) =>
    m.id === tempId || m.tempId === tempId
      ? { ...m, status: 'failed' as const, error: errorMessage }
      : m
  );
}

/**
 * Merges a WebSocket-delivered message into a conversation list, reconciling
 * both exact ID duplicates and optimistic `status: 'sending'` temp messages
 * (including encrypted messages whose server echo carries empty plaintext).
 */
export function mergeIncomingMessage<T extends BaseMessage>(
  list: T[],
  message: T,
  maxMessages = 100
): T[] {
  const exactIdx = list.findIndex((m) => m.id === message.id);
  const tempIdx = list.findIndex(
    (m) =>
      m.status === 'sending' &&
      m.author_id === message.author_id &&
      (m.content === message.content ||
        (Boolean(message.encrypted) && Boolean(m.encrypted)) ||
        (m.uploadingFile && ((message.content || '').includes(m.content) || !m.content)))
  );

  const next = [...list];
  if (exactIdx !== -1) {
    const existing = next[exactIdx];
    const keepDecrypted = Boolean(
      message.encrypted && existing.decryption_status === 'decrypted' && existing.content
    );
    next[exactIdx] = {
      ...existing,
      ...message,
      content: keepDecrypted ? existing.content : message.content,
      attachments: keepDecrypted ? existing.attachments : message.attachments,
      decryption_status: keepDecrypted
        ? 'decrypted'
        : message.encrypted && !message.content
        ? 'decrypting'
        : message.decryption_status,
      status: 'sent',
    };
  } else if (tempIdx !== -1) {
    const existing = next[tempIdx];
    const keepDecrypted = Boolean(
      message.encrypted && existing.decryption_status === 'decrypted' && existing.content
    );
    next[tempIdx] = {
      ...message,
      content: keepDecrypted ? existing.content : message.content,
      attachments: keepDecrypted ? existing.attachments : message.attachments,
      decryption_status: keepDecrypted
        ? 'decrypted'
        : message.encrypted && !message.content
        ? 'decrypting'
        : message.decryption_status,
      status: 'sent',
      tempId: existing.tempId || existing.id,
    };
  } else {
    next.push({
      ...message,
      decryption_status:
        message.encrypted && !message.content ? 'decrypting' : message.decryption_status,
      status: 'sent',
    });
  }

  return next.length > maxMessages ? next.slice(-maxMessages) : next;
}

export function applyDecodedToList<T extends BaseMessage>(
  list: T[],
  decMap: Map<string, DecodedMessageResult>
): T[] {
  return list.map((m) => {
    const dec = decMap.get(m.id);
    return dec
      ? {
          ...m,
          content: dec.content,
          attachments: dec.attachments as any,
          decryption_status: dec.decryptionStatus,
        }
      : m;
  });
}

export async function decodeMessagesIntoMap<T extends BaseMessage>(
  messages: T[],
  filterFn: (m: T) => boolean = (m) => Boolean(m.encrypted)
): Promise<Map<string, DecodedMessageResult>> {
  const targets = messages.filter(filterFn);
  const decMap = new Map<string, DecodedMessageResult>();
  if (targets.length === 0) return decMap;

  const settled = await Promise.allSettled(targets.map((m) => messageCodec.decodeMessage(m)));
  for (const res of settled) {
    if (res.status === 'fulfilled' && res.value?.id) {
      decMap.set(res.value.id, res.value);
    }
  }
  return decMap;
}

export async function retryDecryptMessages<T extends BaseMessage>(
  messages: T[],
  sessionId: string | undefined,
  onDecoded: (decMap: Map<string, DecodedMessageResult>) => void
): Promise<void> {
  const decMap = await decodeMessagesIntoMap(
    messages,
    (m) =>
      Boolean(m.encrypted) &&
      m.decryption_status !== 'decrypted' &&
      (!sessionId || m.e2ee_meta?.session_id === sessionId)
  );
  if (decMap.size > 0) {
    onDecoded(decMap);
  }
}

export function applyReactionToList<T extends BaseMessage>(
  list: T[],
  messageId: string,
  userId: string,
  emoji: string,
  isAdd: boolean
): T[] {
  return list.map((m) => {
    if (m.id !== messageId) return m;
    const reactions = [...(m.reactions || [])];
    const rxIndex = reactions.findIndex((r) => r.emoji === emoji);

    if (isAdd) {
      if (rxIndex > -1) {
        const rx = reactions[rxIndex];
        if (!rx.user_ids.includes(userId)) {
          reactions[rxIndex] = {
            ...rx,
            count: rx.count + 1,
            user_ids: [...rx.user_ids, userId],
          };
        }
      } else {
        reactions.push({ emoji, count: 1, user_ids: [userId] });
      }
    } else if (rxIndex > -1) {
      const rx = reactions[rxIndex];
      const nextUsers = rx.user_ids.filter((id) => id !== userId);
      if (nextUsers.length === 0) {
        reactions.splice(rxIndex, 1);
      } else {
        reactions[rxIndex] = {
          ...rx,
          count: Math.max(0, rx.count - 1),
          user_ids: nextUsers,
        };
      }
    }

    return { ...m, reactions };
  });
}

export function computeNextPinnedMessages<T extends BaseMessage>(
  currentPinned: T[],
  messageId: string,
  isPinned: boolean,
  findLocalMessage: () => T | undefined
): { nextPinned: T[]; shouldFetch: boolean } {
  if (!isPinned) {
    return {
      nextPinned: currentPinned.filter((m) => m.id !== messageId),
      shouldFetch: false,
    };
  }

  const found = findLocalMessage();
  if (!found) {
    return { nextPinned: currentPinned, shouldFetch: true };
  }

  const pinnedMsg = { ...found, is_pinned: true };
  const alreadyInPinned = currentPinned.some((m) => m.id === messageId);
  return {
    nextPinned: alreadyInPinned
      ? currentPinned.map((m) => (m.id === messageId ? pinnedMsg : m))
      : [pinnedMsg, ...currentPinned],
    shouldFetch: false,
  };
}
