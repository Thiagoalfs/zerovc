import { create } from 'zustand';
import { api } from '../lib/api';
import { User } from '../types';
import { useVoiceStore } from './voiceStore';
import { checkCallEligibility } from '../lib/livekitE2EE';
import { registerSessionReset } from './sessionReset';

export type CallState = 'idle' | 'calling' | 'ringing' | 'connected' | 'ended';

interface CallStoreState {
  callState: CallState;
  roomId: string | null;
  targetUser: User | null;
  incomingCaller: User | null;
  isE2EE: boolean;

  startCall: (roomId: string, recipient: User) => Promise<void>;
  handleIncomingCall: (roomId: string, caller: User, isE2EE?: boolean) => void;
  acceptCall: () => Promise<void>;
  handleCallAccepted: (token: string, livekitUrl: string, roomName: string, isE2EE?: boolean, screenshareToken?: string) => Promise<void>;
  rejectCall: () => Promise<void>;
  endCall: () => Promise<void>;
  handleCallEnded: () => Promise<void>;
}

const IDLE_CALL_STATE = {
  callState: 'idle' as CallState,
  roomId: null,
  targetUser: null,
  incomingCaller: null,
  isE2EE: false,
};

export const useCallStore = create<CallStoreState>((set, get) => ({
  ...IDLE_CALL_STATE,

  startCall: async (roomId: string, recipient: User) => {
    set({
      callState: 'calling',
      roomId,
      targetUser: recipient,
      incomingCaller: null,
      isE2EE: false,
    });

    try {
      const res = await api.dms.inviteCall(roomId);
      const isE2EE = Boolean((res as any)?.e2ee_enabled);
      if (isE2EE) {
        const eligibility = checkCallEligibility({ isE2EERoom: true });
        if (eligibility.status === 'BLOCKED') {
          if (typeof window !== 'undefined') {
            window.dispatchEvent(
              new CustomEvent('zerovc:upgrade_required', {
                detail: { modal: 'UPGRADE_REQUIRED', reason: 'E2EE_CALL_UNSUPPORTED' },
              })
            );
          }
          set(IDLE_CALL_STATE);
          throw new Error('E2EE_CALL_UNSUPPORTED: Platform lacks Insertable Streams. Plaintext fallback strictly forbidden.');
        }
      }
    } catch (err) {
      console.error('Failed to initiate call:', err);
      set(IDLE_CALL_STATE);
      throw err;
    }
  },

  handleIncomingCall: (roomId: string, caller: User, isE2EE?: boolean) => {
    if (get().callState !== 'idle') {
      return;
    }

    if (isE2EE) {
      const eligibility = checkCallEligibility({ isE2EERoom: true });
      if (eligibility.status === 'BLOCKED') {
        if (typeof window !== 'undefined') {
          window.dispatchEvent(
            new CustomEvent('zerovc:upgrade_required', {
              detail: { modal: 'UPGRADE_REQUIRED', reason: 'E2EE_CALL_UNSUPPORTED' },
            })
          );
        }
        return;
      }
    }

    set({
      callState: 'ringing',
      roomId,
      incomingCaller: caller,
      targetUser: caller,
      isE2EE: Boolean(isE2EE),
    });
  },

  acceptCall: async () => {
    const { roomId } = get();
    if (!roomId) return;

    try {
      const res = await api.dms.acceptCall(roomId);
      const isE2EE = Boolean((res as any)?.e2ee_enabled);
      if (isE2EE) {
        const eligibility = checkCallEligibility({ isE2EERoom: true });
        if (eligibility.status === 'BLOCKED') {
          if (typeof window !== 'undefined') {
            window.dispatchEvent(
              new CustomEvent('zerovc:upgrade_required', {
                detail: { modal: 'UPGRADE_REQUIRED', reason: 'E2EE_CALL_UNSUPPORTED' },
              })
            );
          }
          set(IDLE_CALL_STATE);
          throw new Error('E2EE_CALL_UNSUPPORTED: Platform lacks Insertable Streams. Plaintext fallback strictly forbidden.');
        }
      }
      await get().handleCallAccepted(res.token, res.livekit_url, res.room_name, isE2EE, res.screenshare_token);
    } catch (err) {
      console.error('Failed to accept call:', err);
      set(IDLE_CALL_STATE);
      throw err;
    }
  },

  handleCallAccepted: async (token: string, livekitUrl: string, _roomName: string, isE2EE?: boolean, screenshareToken?: string) => {
    const { roomId, targetUser, incomingCaller } = get();
    const recipient = targetUser || incomingCaller;
    if (!roomId || !recipient) return;

    if (isE2EE) {
      const eligibility = checkCallEligibility({ isE2EERoom: true });
      if (eligibility.status === 'BLOCKED') {
        if (typeof window !== 'undefined') {
          window.dispatchEvent(
            new CustomEvent('zerovc:upgrade_required', {
              detail: { modal: 'UPGRADE_REQUIRED', reason: 'E2EE_CALL_UNSUPPORTED' },
            })
          );
        }
        set(IDLE_CALL_STATE);
        throw new Error('E2EE_CALL_UNSUPPORTED: Platform lacks Insertable Streams. Plaintext fallback strictly forbidden.');
      }
    }

    try {
      await useVoiceStore.getState().joinDMCall(roomId, recipient, token, livekitUrl, isE2EE, screenshareToken);
      set({
        callState: 'connected',
        incomingCaller: null,
        isE2EE: Boolean(isE2EE),
      });
    } catch (err) {
      console.error('Failed to connect LiveKit in DM call:', err);
      set(IDLE_CALL_STATE);
    }
  },

  rejectCall: async () => {
    const { roomId } = get();
    if (roomId) {
      try {
        await api.dms.rejectCall(roomId);
      } catch (err) {
        console.error('Failed to reject call:', err);
      }
    }
    set(IDLE_CALL_STATE);
  },

  endCall: async () => {
    const { roomId } = get();
    if (roomId) {
      try {
        await api.dms.leaveCall(roomId);
      } catch (err) {
        console.error('Failed to leave call:', err);
      }
    }

    await useVoiceStore.getState().leaveVoice();
    set(IDLE_CALL_STATE);
  },

  handleCallEnded: async () => {
    await useVoiceStore.getState().leaveVoice();
    set(IDLE_CALL_STATE);
  },
}));

registerSessionReset(async () => {
  await useCallStore.getState().endCall();
  useCallStore.setState(IDLE_CALL_STATE);
});
