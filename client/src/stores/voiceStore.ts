import { create } from 'zustand';
import { Participant, DisconnectReason } from 'livekit-client';
import { api, postKeepalive } from '../lib/api';
import { getDesktopAPI, isTauri } from '../lib/platform';
import { livekit } from '../lib/livekit';
import { User, DMGroup } from '../types';
import { checkCallEligibility, createE2EEOptions, livekitE2EEManager } from '../lib/livekitE2EE';
import { callKeyManager } from '../crypto/callKeys';
import {
  playJoinVoiceSound,
  playLeaveVoiceSound,
  playUserJoinCallSound,
  playUserLeaveCallSound,
  playStartStreamSound,
  playStopStreamSound,
  playMuteSound,
  playUnmuteSound,
  playDeafenSound,
  playUndeafenSound,
} from '../utils/audio';
import { showAlert } from './confirmModalStore';
import { useAuthStore } from './authStore';
import { useGuildStore } from './guildStore';
import { registerSessionReset } from './sessionReset';

export type VoiceType = 'guild' | 'dm' | 'group';

interface VoiceState {
  voiceType: VoiceType | null;
  currentChannelId: string | null;
  currentGuildId: string | null;
  dmRoomId: string | null;
  dmRecipient: User | null;
  dmGroupId: string | null;
  dmGroup: DMGroup | null;
  isConnected: boolean;
  isConnecting: boolean;
  connectedAt: number | null;
  isMuted: boolean;
  isDeafened: boolean;
  isServerMuted: boolean;
  isServerDeafened: boolean;
  isScreensharing: boolean;
  isCameraOn: boolean;
  participants: Participant[];
  speakingUserIds: string[];
  deafenedUserIds: string[];
  userVolumes: Record<string, number>;
  streamVolumes: Record<string, number>;
  watchedParticipantId: string | null;
  watchedParticipantIds: string[];
  voiceError: string | null;
  clearVoiceError: () => void;

  watchParticipant: (identity: string, mode?: 'exclusive' | 'additive') => void;
  unwatchParticipant: (identity: string) => void;
  toggleWatchParticipant: (identity: string) => void;
  unwatchAll: () => void;
  setWatchedParticipant: (identity: string | null) => void;

  joinVoice: (channelId: string, guildId?: string) => Promise<void>;
  joinDMCall: (roomId: string, recipient: User, token?: string, livekitUrl?: string, isE2EE?: boolean, screenshareToken?: string) => Promise<void>;
  joinGroupVoice: (groupId: string, group?: DMGroup) => Promise<void>;
  leaveVoice: () => Promise<void>;

  toggleMute: () => Promise<void>;
  toggleDeafen: () => Promise<void>;
  toggleCamera: () => Promise<void>;
  setUserVolume: (userId: string, volume: number) => void;
  setStreamVolume: (userId: string, volume: number) => void;
  startScreenShare: (
    sourceId?: string,
    config?: { resolution?: '480p' | '720p' | '1080p'; fps?: 15 | 30 | 60; includeAudio?: boolean },
    gameFamily?: any
  ) => Promise<void>;
  stopScreenShare: () => Promise<void>;
}

const loadSavedUserVolumes = (): Record<string, number> => {
  try {
    const raw = localStorage.getItem('zerovc_user_volumes');
    return raw ? JSON.parse(raw) : {};
  } catch {
    return {};
  }
};

const loadSavedStreamVolumes = (): Record<string, number> => {
  try {
    const raw = localStorage.getItem('zerovc_stream_volumes');
    return raw ? JSON.parse(raw) : {};
  } catch {
    return {};
  }
};

const loadSavedMuteState = (): boolean => {
  try {
    return localStorage.getItem('zerovc_user_muted') === 'true';
  } catch {
    return false;
  }
};

const loadSavedDeafenState = (): boolean => {
  try {
    return localStorage.getItem('zerovc_user_deafened') === 'true';
  } catch {
    return false;
  }
};

const saveUserVolumesToStorage = (volumes: Record<string, number>) => {
  try {
    localStorage.setItem('zerovc_user_volumes', JSON.stringify(volumes));
  } catch {}
};

const saveStreamVolumesToStorage = (volumes: Record<string, number>) => {
  try {
    localStorage.setItem('zerovc_stream_volumes', JSON.stringify(volumes));
  } catch {}
};

const initialUserVolumes = loadSavedUserVolumes();
const initialStreamVolumes = loadSavedStreamVolumes();
const initialMuted = loadSavedMuteState();
const initialDeafened = loadSavedDeafenState();

/**
 * Safely resolves the local device UUID.
 * Guarantees a valid RFC4122 v4 UUID, preventing PostgreSQL syntax errors
 * caused by invalid placeholder strings like 'local_device'.
 */
const getLocalDeviceId = (): string => {
  try {
    const stored = typeof localStorage !== 'undefined' ? localStorage.getItem('zerovc_device_id') : null;
    if (stored && stored !== 'local_device' && stored.trim().length > 0) {
      return stored.trim();
    }
    const generated =
      typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function'
        ? crypto.randomUUID()
        : '10000000-1000-4000-8000-100000000000'.replace(/[018]/g, (c: any) =>
            (c ^ (crypto.getRandomValues(new Uint8Array(1))[0] & (15 >> (c / 4)))).toString(16)
          );
    if (typeof localStorage !== 'undefined') {
      localStorage.setItem('zerovc_device_id', generated);
    }
    return generated;
  } catch {
    return '00000000-0000-0000-0000-000000000000';
  }
};

/**
 * Extracts the E2EE device ID from LiveKit participant metadata.
 * Participant metadata contains JSON with optional device_id.
 * Falls back to participant.identity if metadata is absent or unparseable.
 */
const extractParticipantDeviceId = (participant: Participant): string => {
  if (participant.metadata) {
    try {
      const meta = JSON.parse(participant.metadata);
      if (meta && typeof meta.device_id === 'string' && meta.device_id.trim().length > 0) {
        return meta.device_id.trim();
      }
    } catch {
      // Safely ignore non-JSON or legacy metadata
    }
  }
  return participant.identity;
};

let activeConnectionEpoch = 0;

export const useVoiceStore = create<VoiceState>((set, get) => {
  // Helper to attach LiveKit room connection listeners and sync state
  const connectLiveKitRoom = async (
    livekitUrl: string,
    token: string,
    shouldMute: boolean,
    shouldDeafen: boolean,
    isE2EERoom: boolean = false,
    callId?: string,
    sessionEpoch: number = 0,
    screenshareToken?: string
  ) => {
    let e2eeSetup = undefined;
    if (isE2EERoom) {
      const eligibility = checkCallEligibility({ isE2EERoom: true });
      if (eligibility.status === 'BLOCKED') {
        if (typeof window !== 'undefined') {
          window.dispatchEvent(
            new CustomEvent('zerovc:upgrade_required', {
              detail: { modal: 'UPGRADE_REQUIRED', reason: 'E2EE_CALL_UNSUPPORTED' },
            })
          );
        }
        throw new Error('E2EE_CALL_UNSUPPORTED: Platform lacks Insertable Streams. Plaintext fallback strictly forbidden.');
      }
      e2eeSetup = createE2EEOptions();
    }

    let prevParticipantIds = new Set<string>();
    let prevScreenShareIds = new Set<string>();
    let isInitialSync = true;
    const participantDeviceMap = new Map<string, string>();

    await livekit.connect(livekitUrl, token, {
      autoEnableMicrophone: !shouldMute,
      screenshareToken,
      onParticipantsChanged: (participants) => {
        set({ participants });

        if (!isInitialSync && get().isConnected) {
          const currentIds = new Set(participants.map((p) => p.identity));
          // Another user joined
          for (const p of participants) {
            if (!p.isLocal && !prevParticipantIds.has(p.identity)) {
              playUserJoinCallSound();
              break;
            }
          }
          // Another user left
          for (const prevId of prevParticipantIds) {
            if (!currentIds.has(prevId)) {
              playUserLeaveCallSound();
              break;
            }
          }
        }
        prevParticipantIds = new Set(participants.map((p) => p.identity));

        // Apply saved user & stream volumes to participants
        const { userVolumes, streamVolumes } = get();
        participants.forEach((p) => {
          if (!p.isLocal) {
            if (userVolumes[p.identity] !== undefined) {
              livekit.setUserVolume(p.identity, userVolumes[p.identity]);
            }
            if (streamVolumes[p.identity] !== undefined) {
              livekit.setStreamVolume(p.identity, streamVolumes[p.identity]);
            }
          }
        });
      },
      onSpeakingChanged: (speakingUserIds) => {
        const nextIds = get().isDeafened ? [] : speakingUserIds;
        const current = get().speakingUserIds;
        if (
          current.length === nextIds.length &&
          current.every((id, idx) => id === nextIds[idx])
        ) {
          return;
        }
        set({ speakingUserIds: nextIds });
      },
      onDeafenedChanged: (deafenedUserIds) => {
        set({ deafenedUserIds });
      },
      onTrackUpdated: () => {
        const room = livekit.getRoom();
        if (room) {
          const participants = livekit.getVisibleParticipants();
          set({ participants });

          const currentScreenShares = new Set(
            participants.filter((p) => p.isScreenShareEnabled).map((p) => p.identity)
          );

          if (!isInitialSync && get().isConnected) {
            // Screen share started
            for (const id of currentScreenShares) {
              if (!prevScreenShareIds.has(id)) {
                playStartStreamSound();
                break;
              }
            }
            // Screen share stopped
            for (const prevId of prevScreenShareIds) {
              if (!currentScreenShares.has(prevId)) {
                playStopStreamSound();
                break;
              }
            }
          }
          prevScreenShareIds = currentScreenShares;

          const { userVolumes, streamVolumes } = get();
          participants.forEach((p) => {
            if (!p.isLocal) {
              if (userVolumes[p.identity] !== undefined) {
                livekit.setUserVolume(p.identity, userVolumes[p.identity]);
              }
              if (streamVolumes[p.identity] !== undefined) {
                livekit.setStreamVolume(p.identity, streamVolumes[p.identity]);
              }
            }
          });
        }
      },
      onScreenShareEnded: () => {
        set({ isScreensharing: false });
        playStopStreamSound();
        const { currentChannelId, voiceType } = get();
        if (voiceType === 'guild' && currentChannelId) {
          api.channels.updateVoiceState(currentChannelId, { is_screensharing: false }).catch(() => {});
        }
      },
      onParticipantConnected: (participant) => {
        if (participant.identity.startsWith('screenshare:')) return;
        const deviceId = extractParticipantDeviceId(participant);
        participantDeviceMap.set(participant.identity, deviceId);
        callKeyManager.registerDeviceUser(deviceId, participant.identity);
        callKeyManager.handleParticipantJoined(deviceId);
      },
      onParticipantDisconnected: (participant) => {
        if (participant.identity.startsWith('screenshare:')) {
          const ownerIdentity = participant.identity.slice('screenshare:'.length);
          get().unwatchParticipant(ownerIdentity);
          return;
        }
        get().unwatchParticipant(participant.identity);
        const { voiceType, currentChannelId } = get();
        if (voiceType === 'guild' && currentChannelId) {
          useGuildStore.getState().updateVoiceState('leave', undefined, currentChannelId, participant.identity);
        }
        const deviceId = participantDeviceMap.get(participant.identity) || extractParticipantDeviceId(participant);
        participantDeviceMap.delete(participant.identity);
        callKeyManager.handleParticipantLeft(deviceId);
      },
      onDisconnected: (reason) => {
        // If this disconnect event is from an older room/session that was superseded by switching calls, ignore it
        if (sessionEpoch !== activeConnectionEpoch) {
          console.warn('[Voice] Ignored onDisconnected from stale epoch:', sessionEpoch, 'current:', activeConnectionEpoch);
          return;
        }

        participantDeviceMap.clear();
        callKeyManager.endCall();
        livekitE2EEManager.cleanup();
        console.warn('[Voice] LiveKit room disconnected. Reason:', reason);
        playLeaveVoiceSound();
        const isDuplicate =
          reason === DisconnectReason.DUPLICATE_IDENTITY ||
          String(reason).toLowerCase().includes('duplicate');

        set({
          voiceType: null,
          currentChannelId: null,
          currentGuildId: null,
          dmRoomId: null,
          dmRecipient: null,
          dmGroupId: null,
          dmGroup: null,
          isConnected: false,
          isConnecting: false,
          isScreensharing: false,
          isCameraOn: false,
          participants: [],
          speakingUserIds: [],
          watchedParticipantId: null,
          watchedParticipantIds: [],
        });

        if (isDuplicate) {
          showAlert({
            title: 'Sessão Concorrente',
            message: 'Você entrou na chamada por outro dispositivo ou navegador.',
            variant: 'warning',
          });
        }
      },
    }, e2eeSetup);

    if (sessionEpoch !== activeConnectionEpoch) {
      console.warn('[Voice] connectLiveKitRoom finished but epoch was superseded. Disconnecting room for epoch:', sessionEpoch);
      livekit.disconnect().catch(() => {});
      return;
    }

    // Sync pre-existing room participants into CallKeyManager immediately after connect
    if (isE2EERoom && callId) {
      const myDeviceId = getLocalDeviceId();
      const existingDeviceIds: string[] = [];
      const room = livekit.getRoom();

      if (room && room.remoteParticipants) {
        for (const participant of room.remoteParticipants.values()) {
          if (participant.identity.startsWith('screenshare:')) continue;
          const devId = extractParticipantDeviceId(participant);
          participantDeviceMap.set(participant.identity, devId);
          callKeyManager.registerDeviceUser(devId, participant.identity);
          existingDeviceIds.push(devId);
        }
      }

      await callKeyManager.startCall(callId, myDeviceId, existingDeviceIds);
    }

    playJoinVoiceSound();

    if (shouldDeafen) {
      livekit.setDeafened(true).catch(() => {});
      livekit.setMuted(true).catch(() => {});
    } else if (shouldMute) {
      livekit.setMuted(true).catch(() => {});
    }

    set({
      isConnected: true,
      isConnecting: false,
      connectedAt: Date.now(),
      isMuted: shouldMute,
      isDeafened: shouldDeafen,
      isCameraOn: false,
      isScreensharing: false,
    });

    setTimeout(() => {
      isInitialSync = false;
    }, 500);
  };

  const cleanupPreviousConnection = async (prev?: {
    voiceType: VoiceType | null;
    channelId: string | null;
    guildId: string | null;
    dmRoomId: string | null;
    dmGroupId: string | null;
    isScreensharing: boolean;
  }) => {
    callKeyManager.endCall();
    livekitE2EEManager.cleanup();

    const currentUserId = useAuthStore.getState().user?.id;
    if (currentUserId && prev?.voiceType === 'guild' && prev.channelId) {
      useGuildStore.getState().updateVoiceState('leave', undefined, prev.channelId, currentUserId);
    }

    if (prev?.voiceType === 'guild' && prev.channelId) {
      api.channels.leaveVoice(prev.channelId).catch(() => {});
    } else if (prev?.voiceType === 'dm' && prev.dmRoomId) {
      api.dms.leaveCall(prev.dmRoomId).catch(() => {});
    }
    await livekit.disconnect().catch(() => {});
  };

  return {
    voiceType: null,
    voiceError: null,
    clearVoiceError: () => set({ voiceError: null }),
    currentChannelId: null,
    currentGuildId: null,
    dmRoomId: null,
    dmRecipient: null,
    dmGroupId: null,
    dmGroup: null,
    isConnected: false,
    isConnecting: false,
    connectedAt: null,
    isMuted: initialMuted || initialDeafened,
    isDeafened: initialDeafened,
    isServerMuted: false,
    isServerDeafened: false,
    isScreensharing: false,
    isCameraOn: false,
    participants: [],
    speakingUserIds: [],
    deafenedUserIds: [],
    userVolumes: initialUserVolumes,
    streamVolumes: initialStreamVolumes,
    watchedParticipantId: null,
    watchedParticipantIds: [],

    watchParticipant: (identity: string, mode: 'exclusive' | 'additive' = 'exclusive') => {
      const current = get().watchedParticipantIds;
      if (mode === 'exclusive') {
        current.forEach((id) => {
          if (id !== identity) {
            livekit.setStreamSubscribed(id, false);
          }
        });
        livekit.setStreamSubscribed(identity, true);
        set({
          watchedParticipantIds: [identity],
          watchedParticipantId: identity,
        });
      } else {
        if (!current.includes(identity)) {
          livekit.setStreamSubscribed(identity, true);
          const next = [...current, identity];
          set({
            watchedParticipantIds: next,
            watchedParticipantId: identity,
          });
        }
      }
    },

    unwatchParticipant: (identity: string) => {
      const current = get().watchedParticipantIds;
      livekit.setStreamSubscribed(identity, false);
      const next = current.filter((id) => id !== identity);
      set({
        watchedParticipantIds: next,
        watchedParticipantId: next.length > 0 ? next[next.length - 1] : null,
      });
    },

    toggleWatchParticipant: (identity: string) => {
      const current = get().watchedParticipantIds;
      if (current.includes(identity)) {
        get().unwatchParticipant(identity);
      } else {
        get().watchParticipant(identity, 'additive');
      }
    },

    unwatchAll: () => {
      const current = get().watchedParticipantIds;
      current.forEach((id) => {
        livekit.setStreamSubscribed(id, false);
      });
      set({
        watchedParticipantIds: [],
        watchedParticipantId: null,
      });
    },

    setWatchedParticipant: (identity: string | null) => {
      if (!identity) {
        get().unwatchAll();
      } else {
        get().watchParticipant(identity, 'exclusive');
      }
    },

    joinVoice: async (channelId: string, guildId?: string) => {
      // If already in this channel or currently connecting to it, do nothing
      if (
        get().voiceType === 'guild' &&
        get().currentChannelId === channelId &&
        (get().isConnected || get().isConnecting)
      ) {
        return;
      }

      // Snapshot previous connection state BEFORE setting new state
      const prev = {
        voiceType: get().voiceType,
        channelId: get().currentChannelId,
        guildId: get().currentGuildId,
        dmRoomId: get().dmRoomId,
        dmGroupId: get().dmGroupId,
        isScreensharing: get().isScreensharing,
      };

      activeConnectionEpoch++;
      const currentEpoch = activeConnectionEpoch;

      // Update UI state immediately for instant feedback
      set({
        voiceType: 'guild',
        isConnecting: true,
        voiceError: null,
        currentChannelId: channelId,
        currentGuildId: guildId || null,
        dmRoomId: null,
        dmRecipient: null,
        dmGroupId: null,
        dmGroup: null,
      });

      const isPTT = localStorage.getItem('zerovc_input_mode') === 'ptt';
      const shouldDeafen = get().isDeafened;
      const shouldMute = shouldDeafen || isPTT || get().isMuted;

      let joinedBackend = false;
      try {
        const tJoinStart = performance.now();
        // Parallelize token fetch with cleanup of previous connection to eliminate sequential waiting
        const [res] = await Promise.all([
          api.channels.joinVoice(channelId, {
            is_muted: shouldMute,
            is_deafened: shouldDeafen,
          }),
          cleanupPreviousConnection(prev),
        ]);
        joinedBackend = true;
        const apiMs = Math.round(performance.now() - tJoinStart);

        // Check if superseded by a newer join attempt
        if (currentEpoch !== activeConnectionEpoch) {
          api.channels.leaveVoice(channelId).catch(() => {});
          return;
        }

        const tLivekitStart = performance.now();
        await connectLiveKitRoom(
          res.livekit_url,
          res.token,
          shouldMute,
          shouldDeafen,
          Boolean((res as any)?.e2ee_enabled),
          channelId,
          currentEpoch,
          res.screenshare_token
        );
        const livekitMs = Math.round(performance.now() - tLivekitStart);
        console.log(
          `[Voice][Timing] joinVoice channel=${channelId}: api+cleanup=${apiMs}ms, livekit=${livekitMs}ms, total=${Math.round(
            performance.now() - tJoinStart
          )}ms`
        );

        if (currentEpoch !== activeConnectionEpoch) return;

        // Sync initial voice state with backend
        if (shouldMute || shouldDeafen) {
          api.channels
            .updateVoiceState(channelId, {
              is_muted: shouldMute,
              is_deafened: shouldDeafen,
            })
            .catch(() => {});
        }
      } catch (err: any) {
        if (joinedBackend) {
          const currentUserId = useAuthStore.getState().user?.id;
          if (currentUserId) {
            useGuildStore.getState().updateVoiceState('leave', undefined, channelId, currentUserId);
          }
          api.channels.leaveVoice(channelId).catch(() => {});
        }
        if (currentEpoch !== activeConnectionEpoch) return;
        callKeyManager.endCall();
        livekitE2EEManager.cleanup();
        livekit.disconnect().catch(() => {});
        const errMsg = err?.message || String(err) || 'Falha ao conectar à chamada de voz';
        console.error('[Voice] Failed to join guild voice:', err);
        if (isTauri()) {
          const diag = `RTCPeerConnection=${typeof RTCPeerConnection}, secure=${typeof window !== 'undefined' ? window.isSecureContext : 'n/a'}, origin=${typeof window !== 'undefined' ? window.location.origin : 'n/a'}, addTransceiver=${typeof RTCPeerConnection !== 'undefined' ? typeof RTCPeerConnection.prototype?.addTransceiver : 'n/a'}, addTrack=${typeof RTCPeerConnection !== 'undefined' ? typeof RTCPeerConnection.prototype?.addTrack : 'n/a'}`;
          void import('@tauri-apps/api/core')
            .then(({ invoke }) => invoke('log_frontend_error', { tag: 'Voice', message: `${errMsg} | ${diag}` }))
            .catch(() => {});
        }
        set({
          voiceType: null,
          isConnected: false,
          isConnecting: false,
          voiceError: errMsg,
          currentChannelId: null,
          currentGuildId: null,
          participants: [],
          speakingUserIds: [],
          deafenedUserIds: [],
        });
      }
    },

    joinDMCall: async (roomId: string, recipient: User, token?: string, livekitUrl?: string, isE2EE?: boolean, screenshareToken?: string) => {
      if (
        get().voiceType === 'dm' &&
        get().dmRoomId === roomId &&
        (get().isConnected || get().isConnecting)
      ) {
        return;
      }

      const prev = {
        voiceType: get().voiceType,
        channelId: get().currentChannelId,
        guildId: get().currentGuildId,
        dmRoomId: get().dmRoomId,
        dmGroupId: get().dmGroupId,
        isScreensharing: get().isScreensharing,
      };

      activeConnectionEpoch++;
      const currentEpoch = activeConnectionEpoch;

      // Update UI state immediately for instant feedback
      set({
        voiceType: 'dm',
        isConnecting: true,
        dmRoomId: roomId,
        dmRecipient: recipient,
        currentChannelId: null,
        currentGuildId: null,
        dmGroupId: null,
        dmGroup: null,
      });

      const isPTT = localStorage.getItem('zerovc_input_mode') === 'ptt';
      const shouldDeafen = get().isDeafened;
      const shouldMute = shouldDeafen || isPTT || get().isMuted;

      try {
        const fetchTokenPromise = (token && livekitUrl)
          ? Promise.resolve({
              token,
              screenshare_token: screenshareToken,
              livekit_url: livekitUrl,
              e2ee_enabled: isE2EE,
            })
          : api.dms.acceptCall(roomId).then((res) => ({
              token: res.token,
              screenshare_token: res.screenshare_token,
              livekit_url: res.livekit_url,
              e2ee_enabled: (res as any)?.e2ee_enabled !== undefined ? Boolean((res as any)?.e2ee_enabled) : isE2EE,
            }));

        const [res] = await Promise.all([
          fetchTokenPromise,
          cleanupPreviousConnection(prev),
        ]);

        if (currentEpoch !== activeConnectionEpoch) return;

        await connectLiveKitRoom(
          res.livekit_url,
          res.token,
          shouldMute,
          shouldDeafen,
          Boolean(res.e2ee_enabled),
          roomId,
          currentEpoch,
          res.screenshare_token
        );
      } catch (err) {
        if (currentEpoch !== activeConnectionEpoch) return;
        callKeyManager.endCall();
        livekitE2EEManager.cleanup();
        livekit.disconnect().catch(() => {});
        api.dms.leaveCall(roomId).catch(() => {});
        console.error('[Voice] Failed to join DM call:', err);
        set({
          voiceType: null,
          isConnected: false,
          isConnecting: false,
          dmRoomId: null,
          dmRecipient: null,
          participants: [],
          speakingUserIds: [],
          deafenedUserIds: [],
        });
        throw err;
      }
    },

    joinGroupVoice: async (groupId: string, group?: DMGroup) => {
      if (
        get().voiceType === 'group' &&
        get().dmGroupId === groupId &&
        (get().isConnected || get().isConnecting)
      ) {
        return;
      }

      const prev = {
        voiceType: get().voiceType,
        channelId: get().currentChannelId,
        guildId: get().currentGuildId,
        dmRoomId: get().dmRoomId,
        dmGroupId: get().dmGroupId,
        isScreensharing: get().isScreensharing,
      };

      activeConnectionEpoch++;
      const currentEpoch = activeConnectionEpoch;

      // Update UI state immediately for instant feedback
      set({
        voiceType: 'group',
        isConnecting: true,
        dmGroupId: groupId,
        dmGroup: group || null,
        currentChannelId: null,
        currentGuildId: null,
        dmRoomId: null,
        dmRecipient: null,
      });

      const isPTT = localStorage.getItem('zerovc_input_mode') === 'ptt';
      const shouldDeafen = get().isDeafened;
      const shouldMute = shouldDeafen || isPTT || get().isMuted;

      try {
        const [res] = await Promise.all([
          api.dmGroups.getVoiceToken(groupId),
          cleanupPreviousConnection(prev),
        ]);

        if (currentEpoch !== activeConnectionEpoch) return;

        await connectLiveKitRoom(
          res.livekit_url,
          res.token,
          shouldMute,
          shouldDeafen,
          Boolean((res as any)?.e2ee_enabled),
          groupId,
          currentEpoch,
          res.screenshare_token
        );
      } catch (err) {
        if (currentEpoch !== activeConnectionEpoch) return;
        callKeyManager.endCall();
        livekitE2EEManager.cleanup();
        livekit.disconnect().catch(() => {});
        console.error('[Voice] Failed to join DM group voice:', err);
        set({
          voiceType: null,
          isConnected: false,
          isConnecting: false,
          dmGroupId: null,
          dmGroup: null,
          participants: [],
          speakingUserIds: [],
          deafenedUserIds: [],
        });
        throw err;
      }
    },

    leaveVoice: async () => {
      activeConnectionEpoch++;
      callKeyManager.endCall();
      livekitE2EEManager.cleanup();
      const { voiceType, currentChannelId, dmRoomId, isConnected, isConnecting } = get();
      if (!voiceType && !currentChannelId && !dmRoomId) return;

      if (isConnected || isConnecting) {
        playLeaveVoiceSound();
      }

      const currentUserId = useAuthStore.getState().user?.id;
      if (currentUserId && currentChannelId) {
        useGuildStore.getState().updateVoiceState('leave', undefined, currentChannelId, currentUserId);
      }

      // Stop screen share and disconnect LiveKit immediately so remote peers see exit without waiting on HTTP
      const stopSharePromise = get().stopScreenShare().catch(() => {});
      const apiLeavePromise = (async () => {
        try {
          if (voiceType === 'guild' && currentChannelId) {
            await api.channels.leaveVoice(currentChannelId);
          } else if (voiceType === 'dm' && dmRoomId) {
            await api.dms.leaveCall(dmRoomId);
          }
        } catch (err) {
          console.warn('[Voice] Failed to notify leave API:', err);
        }
      })();

      await Promise.allSettled([stopSharePromise, livekit.disconnect(), apiLeavePromise]);

      set({
        voiceType: null,
        currentChannelId: null,
        currentGuildId: null,
        dmRoomId: null,
        dmRecipient: null,
        dmGroupId: null,
        dmGroup: null,
        isConnected: false,
        isConnecting: false,
        connectedAt: null,
        isServerMuted: false,
        isServerDeafened: false,
        isScreensharing: false,
        isCameraOn: false,
        participants: [],
        speakingUserIds: [],
        deafenedUserIds: [],
        watchedParticipantId: null,
        watchedParticipantIds: [],
      });
    },

    toggleMute: async () => {
      const { isMuted, isDeafened, isServerMuted, isServerDeafened, currentChannelId, voiceType } = get();
      const nextMuted = !isMuted;
      const nextDeafened = nextMuted ? isDeafened : false;

      try {
        localStorage.setItem('zerovc_user_muted', String(nextMuted));
        localStorage.setItem('zerovc_user_deafened', String(nextDeafened));
      } catch {}

      set({ isMuted: nextMuted, isDeafened: nextDeafened });

      if (nextMuted) {
        playMuteSound();
      } else {
        playUnmuteSound();
      }

      const effectiveDeafened = nextDeafened || isServerDeafened;
      const effectiveMuted = nextMuted || isServerMuted || effectiveDeafened;

      try {
        await livekit.setMuted(effectiveMuted);
        if (!nextMuted && isDeafened) {
          await livekit.setDeafened(effectiveDeafened);
        }
      } catch (err) {
        console.warn('[Voice] Failed to apply mute state:', err);
      }

      if (voiceType === 'guild' && currentChannelId) {
        try {
          await api.channels.updateVoiceState(currentChannelId, {
            is_muted: nextMuted,
            is_deafened: nextDeafened,
          });
        } catch (err) {
          console.warn('[Voice] Failed to sync mute state:', err);
        }
      }
    },

    toggleDeafen: async () => {
      const { isDeafened, isServerMuted, isServerDeafened, currentChannelId, voiceType } = get();
      const nextDeafened = !isDeafened;
      const nextMuted = nextDeafened ? true : get().isMuted;

      try {
        localStorage.setItem('zerovc_user_deafened', String(nextDeafened));
        if (nextDeafened) {
          localStorage.setItem('zerovc_user_muted', 'true');
        }
      } catch {}

      const effectiveDeafened = nextDeafened || isServerDeafened;
      const effectiveMuted = nextMuted || isServerMuted || effectiveDeafened;

      await livekit.setDeafened(effectiveDeafened);
      if (!effectiveDeafened) {
        await livekit.setMuted(effectiveMuted);
      }

      if (nextDeafened) {
        playDeafenSound();
      } else {
        playUndeafenSound();
      }

      set({
        isDeafened: nextDeafened,
        isMuted: nextMuted,
        ...(effectiveDeafened ? { speakingUserIds: [] } : {}),
      });

      if (voiceType === 'guild' && currentChannelId) {
        try {
          await api.channels.updateVoiceState(currentChannelId, {
            is_deafened: nextDeafened,
            is_muted: nextMuted,
          });
        } catch (err) {
          console.warn('[Voice] Failed to sync deafen state:', err);
        }
      }
    },

    toggleCamera: async () => {
      const { isCameraOn } = get();
      const nextCamera = !isCameraOn;
      try {
        await livekit.setCameraEnabled(nextCamera);
        set({ isCameraOn: nextCamera });
      } catch (err) {
        console.error('[Voice] Failed to toggle camera:', err);
        set({ isCameraOn: false });
      }
    },

    setUserVolume: (userId: string, volume: number) => {
      livekit.setUserVolume(userId, volume);
      const updated = {
        ...get().userVolumes,
        [userId]: volume,
      };
      saveUserVolumesToStorage(updated);
      set({ userVolumes: updated });
    },

    setStreamVolume: (userId: string, volume: number) => {
      livekit.setStreamVolume(userId, volume);
      const updated = {
        ...get().streamVolumes,
        [userId]: volume,
      };
      saveStreamVolumesToStorage(updated);
      set({ streamVolumes: updated });
    },

    startScreenShare: async (
      sourceId?: string,
      config?: { resolution?: '480p' | '720p' | '1080p'; fps?: 15 | 30 | 60; includeAudio?: boolean },
      gameFamily?: any
    ) => {
      const { currentChannelId, voiceType } = get();
      try {
        const started = await livekit.setScreenShareEnabled(true, sourceId, config, gameFamily);
        if (!started) {
          set({ isScreensharing: false });
          return;
        }
        set({ isScreensharing: true });

        if (voiceType === 'guild' && currentChannelId) {
          api.channels.updateVoiceState(currentChannelId, { is_screensharing: true }).catch(() => {});
        }
      } catch (err) {
        console.error('[Voice] Failed to start screen share:', err);
        set({ isScreensharing: false });
      }
    },

    stopScreenShare: async () => {
      const { currentChannelId, voiceType } = get();
      try {
        await livekit.setScreenShareEnabled(false);
        set({ isScreensharing: false });

        if (voiceType === 'guild' && currentChannelId) {
          api.channels.updateVoiceState(currentChannelId, { is_screensharing: false }).catch(() => {});
        }
      } catch (err) {
        console.error('[Voice] Failed to stop screen share:', err);
      }
    },
  };
});

if (typeof window !== 'undefined') {
  let lastTrayState: 'idle' | 'in-call' | 'speaking' | 'muted' | 'deafened' = 'idle';
  useVoiceStore.subscribe((state) => {
    const desktopAPI = getDesktopAPI();
    if (!desktopAPI?.setTrayVoiceState) return;
    const localId = useAuthStore.getState().user?.id;
    const isSpeaking =
      state.isConnected &&
      !state.isMuted &&
      !state.isDeafened &&
      Boolean(localId && state.speakingUserIds.includes(localId));
    const nextState: 'idle' | 'in-call' | 'speaking' | 'muted' | 'deafened' = !state.isConnected
      ? 'idle'
      : state.isDeafened
      ? 'deafened'
      : state.isMuted
      ? 'muted'
      : isSpeaking
      ? 'speaking'
      : 'in-call';
    if (nextState !== lastTrayState) {
      lastTrayState = nextState;
      desktopAPI.setTrayVoiceState(nextState);
    }
  });

  // Clean up backend voice session & desktop tray/sidecar when reloading (Ctrl+R) or closing window
  const cleanupVoiceOnUnload = () => {
    const state = useVoiceStore.getState();
    if (state.isConnected || state.isConnecting) {
      if (state.voiceType === 'guild' && state.currentChannelId) {
        postKeepalive(`/channels/${state.currentChannelId}/leave-voice`);
      } else if (state.voiceType === 'dm' && state.dmRoomId) {
        postKeepalive(`/dms/${state.dmRoomId}/call/leave`);
      }
    }
    const desktopAPI = getDesktopAPI();
    desktopAPI?.setTrayVoiceState?.('idle');
    desktopAPI?.stopNativeScreenShare?.();
  };
  window.addEventListener('beforeunload', cleanupVoiceOnUnload);
}

registerSessionReset(async () => {
  await useVoiceStore.getState().leaveVoice();
  useVoiceStore.setState({
    voiceType: null,
    currentChannelId: null,
    currentGuildId: null,
    dmRoomId: null,
    dmRecipient: null,
    dmGroupId: null,
    dmGroup: null,
    isConnected: false,
    isConnecting: false,
    connectedAt: null,
    isServerMuted: false,
    isServerDeafened: false,
    isScreensharing: false,
    isCameraOn: false,
    participants: [],
    speakingUserIds: [],
    deafenedUserIds: [],
    watchedParticipantId: null,
    watchedParticipantIds: [],
    voiceError: null,
  });
});