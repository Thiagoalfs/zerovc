import { useUserContextMenu } from '../../hooks/useUserContextMenu';
import { useVoiceParticipantUser } from '../../hooks/useVoiceParticipantUser';
import { HeadphonesOff } from '../Common/HeadphonesOff';
import React, { useEffect, useRef, useState } from 'react';
import { Participant, Track, RemoteTrackPublication, ParticipantEvent, VideoQuality } from 'livekit-client';
import { FullscreenVideoOverlay, attachVideoTrack } from './FullscreenVideoOverlay';
import { ParticipantVolumePopover } from './ParticipantVolumePopover';
import {
  MicOff,
  Monitor,
  Maximize2,
  Eye,
  Video,
} from 'lucide-react';
import { useVoiceStore } from '../../stores/voiceStore';
import { useAuthStore } from '../../stores/authStore';
import { useGuildStore } from '../../stores/guildStore';
import { useDMGroupStore } from '../../stores/dmGroupStore';
import { User } from '../../types';
import { formatAssetUrl } from '../../lib/api';
import { livekit } from '../../lib/livekit';
import { renderI420StreamToCanvas } from '../../lib/rustMediaAdapter';
import { ContextMenu } from '../ContextMenu';
import { ModalButton } from '@/components/ui/modal-button';

interface ParticipantCardProps {
  participant: Participant;
  onOpenUserProfile?: (user: User, position?: { x: number; y: number }) => void;
  onOpenDM?: (userId: string) => void;
  onOpenScreenShare?: () => void;
  onWatchStream?: (identity: string, mode: 'exclusive' | 'additive') => void | Promise<void>;
  onClick?: () => void;
  isCompact?: boolean;
  avatarOnly?: boolean;
  showNamePill?: boolean;
}

export const ParticipantCard: React.FC<ParticipantCardProps> = ({
  participant,
  onOpenUserProfile,
  onOpenDM,
  onOpenScreenShare,
  onWatchStream,
  onClick,
  isCompact = false,
  avatarOnly = false,
  showNamePill = true,
}) => {
  const { user } = useAuthStore();
  const { activeGuild } = useGuildStore();
  const { menu, closeContextMenu, handleUserContextMenu } = useUserContextMenu();
  const {
    currentChannelId,
    voiceType,
    dmGroupId,
    speakingUserIds,
    deafenedUserIds,
    isDeafened: isLocalDeafened,
    stopScreenShare,
    watchedParticipantId,
    watchedParticipantIds,
    watchParticipant,
    unwatchParticipant,
    setWatchedParticipant,
  } = useVoiceStore();
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const cameraRef = useRef<HTMLVideoElement | null>(null);
  const localPreviewCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const rustScreenCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const rustCameraCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const fullscreenCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const containerRef = useRef<HTMLDivElement>(null);

  const [isFullscreen, setIsFullscreen] = useState(false);
  const [showVolumeSlider, setShowVolumeSlider] = useState(false);
  const [hasNativePreviewFrame, setHasNativePreviewFrame] = useState(false);
  const [hasRustScreenFrame, setHasRustScreenFrame] = useState(false);
  const [hasRustCameraFrame, setHasRustCameraFrame] = useState(false);
  const [, setTrackUpdateTick] = useState(0);

  // Re-render immediately when LiveKit participant track status changes
  useEffect(() => {
    const handleUpdate = () => {
      setTrackUpdateTick((t) => t + 1);
    };

    participant.on(ParticipantEvent.TrackSubscribed, handleUpdate);
    participant.on(ParticipantEvent.TrackUnsubscribed, handleUpdate);
    participant.on(ParticipantEvent.TrackMuted, handleUpdate);
    participant.on(ParticipantEvent.TrackUnmuted, handleUpdate);
    participant.on(ParticipantEvent.TrackPublished, handleUpdate);
    participant.on(ParticipantEvent.TrackUnpublished, handleUpdate);
    participant.on(ParticipantEvent.IsSpeakingChanged, handleUpdate);
    participant.on(ParticipantEvent.ParticipantMetadataChanged, handleUpdate);

    return () => {
      participant.off(ParticipantEvent.TrackSubscribed, handleUpdate);
      participant.off(ParticipantEvent.TrackUnsubscribed, handleUpdate);
      participant.off(ParticipantEvent.TrackMuted, handleUpdate);
      participant.off(ParticipantEvent.TrackUnmuted, handleUpdate);
      participant.off(ParticipantEvent.TrackPublished, handleUpdate);
      participant.off(ParticipantEvent.TrackUnpublished, handleUpdate);
      participant.off(ParticipantEvent.IsSpeakingChanged, handleUpdate);
      participant.off(ParticipantEvent.ParticipantMetadataChanged, handleUpdate);
    };
  }, [participant]);

  const isLocal = participant.isLocal;
  const {
    resolvedUser,
    targetUser,
    displayName,
    avatarUrl,
    dominantBg,
  } = useVoiceParticipantUser(participant.identity, {
    metadata: participant.metadata,
    name: participant.name,
    isLocal,
  });

  // Check audio mute & deafen status (personal + server moderation)
  const audioPub = participant.getTrackPublication(Track.Source.Microphone);
  const isTrackMuted = !participant.isMicrophoneEnabled && (!audioPub || audioPub.isMuted);
  const guildVoiceSession =
    voiceType === 'guild' && currentChannelId
      ? activeGuild?.channels
          ?.find((c) => c.id === currentChannelId)
          ?.voice_sessions?.find((vs) => vs.user_id === participant.identity)
      : undefined;
  const isServerMuted = Boolean(guildVoiceSession?.server_muted);
  const isServerDeafened = Boolean(guildVoiceSession?.server_deafened);
  const isParticipantDeafened =
    (isLocal ? isLocalDeafened : deafenedUserIds.includes(participant.identity) || Boolean(guildVoiceSession?.is_deafened)) ||
    isServerDeafened;
  const isMuted = isTrackMuted || isServerMuted || isServerDeafened;
  const isSpeaking = speakingUserIds.includes(participant.identity) && !isMuted && !isParticipantDeafened;

  // Check video & screen share track
  const screenPub = participant.getTrackPublication(Track.Source.ScreenShare);
  const cameraPub = participant.getTrackPublication(Track.Source.Camera);

  const isScreenSharing = participant.isScreenShareEnabled || !!screenPub;
  const isCameraEnabled = participant.isCameraEnabled || (!!cameraPub?.track && !cameraPub.isMuted);
  const rustScreenStream = livekit.getRustVideoStreamInfo(participant.identity, 'screen_share');
  const rustCameraStream = livekit.getRustVideoStreamInfo(participant.identity, 'camera');
  const hasScreenVideoTrack = !!screenPub?.track && !screenPub.isMuted;
  const hasCameraVideoTrack =
    (!!cameraPub?.track && !cameraPub.isMuted) || Boolean(rustCameraStream && isCameraEnabled);

  const isWatching =
    (isLocal && isScreenSharing) ||
    (watchedParticipantIds
      ? watchedParticipantIds.includes(participant.identity)
      : watchedParticipantId === participant.identity);
  const hasAnyActiveWatch =
    (watchedParticipantIds && watchedParticipantIds.length > 0) || !!watchedParticipantId;

  const previewAbortRef = useRef<AbortController | null>(null);
  const [isAppFocused, setIsAppFocused] = useState(() =>
    typeof document === 'undefined' ? true : document.hasFocus() && !document.hidden
  );

  // Keep local screen preview active only while ZeroVC has OS window focus (instant abort on blur)
  useEffect(() => {
    if (!isLocal || !isScreenSharing) return;
    const syncFocus = () => {
      const focused = document.hasFocus() && !document.hidden;
      if (!focused && previewAbortRef.current) {
        previewAbortRef.current.abort();
        previewAbortRef.current = null;
      }
      setIsAppFocused(focused);
    };
    const forcePause = () => {
      if (previewAbortRef.current) {
        previewAbortRef.current.abort();
        previewAbortRef.current = null;
      }
      setIsAppFocused(false);
    };
    syncFocus();
    window.addEventListener('focus', syncFocus);
    window.addEventListener('blur', forcePause);
    document.addEventListener('visibilitychange', syncFocus);
    return () => {
      window.removeEventListener('focus', syncFocus);
      window.removeEventListener('blur', forcePause);
      document.removeEventListener('visibilitychange', syncFocus);
    };
  }, [isLocal, isScreenSharing]);

  const isLocalPreviewPaused = isLocal && isScreenSharing && !isAppFocused;
  const nativePreview = isLocal ? livekit.getNativePreviewInfo() : null;
  const useLocalNativePreview = Boolean(nativePreview && isLocal && isScreenSharing);
  const useRustScreenStream = Boolean(
    rustScreenStream && isScreenSharing && isWatching && !useLocalNativePreview && !isLocalPreviewPaused
  );
  const useRustCameraStream = Boolean(
    rustCameraStream && isCameraEnabled && !(isScreenSharing && isWatching)
  );

  // Local OBS-style lossless I420 preview directly from the native sidecar (zero server download)
  useEffect(() => {
    if (!useLocalNativePreview || !nativePreview || !isWatching || isLocalPreviewPaused) {
      setHasNativePreviewFrame(false);
      return;
    }

    const { port, token, width, height } = nativePreview;
    const frameSize = (width * height * 3) >>> 1;
    const controller = new AbortController();
    previewAbortRef.current = controller;
    let cancelled = false;
    let firstFrameDrawn = false;

    const run = async () => {
      try {
        const res = await fetch(`http://127.0.0.1:${port}/preview/${token}`, {
          signal: controller.signal,
          cache: 'no-store',
        });
        if (!res.ok || !res.body) return;

        const reader = res.body.getReader();
        const frameBuf = new Uint8Array(frameSize);
        let offset = 0;

        try {
          while (!cancelled) {
            const { value, done } = await reader.read();
            if (done || !value) break;

            let srcOff = 0;
            while (srcOff < value.length) {
              const copyLen = Math.min(frameSize - offset, value.length - srcOff);
              frameBuf.set(value.subarray(srcOff, srcOff + copyLen), offset);
              offset += copyLen;
              srcOff += copyLen;

              if (offset === frameSize) {
                offset = 0;
                const canvas = fullscreenCanvasRef.current || localPreviewCanvasRef.current;
                if (canvas && typeof VideoFrame !== 'undefined') {
                  if (canvas.width !== width || canvas.height !== height) {
                    canvas.width = width;
                    canvas.height = height;
                  }
                  const ctx = canvas.getContext('2d', { alpha: false });
                  if (ctx) {
                    const vf = new VideoFrame(frameBuf, {
                      format: 'I420',
                      codedWidth: width,
                      codedHeight: height,
                      timestamp: Math.round(performance.now() * 1000),
                      colorSpace: {
                        primaries: 'bt709',
                        transfer: 'bt709',
                        matrix: 'bt709',
                        fullRange: false,
                      },
                    });
                    ctx.drawImage(vf, 0, 0);
                    vf.close();
                    if (!firstFrameDrawn) {
                      firstFrameDrawn = true;
                      setHasNativePreviewFrame(true);
                    }
                  }
                }
              }
            }
          }
        } finally {
          try {
            await reader.cancel();
          } catch {}
        }
      } catch {
        // Aborted on pause/stop/unmount
      }
    };

    void run();
    return () => {
      cancelled = true;
      if (previewAbortRef.current === controller) {
        previewAbortRef.current = null;
      }
      controller.abort();
    };
  }, [
    useLocalNativePreview,
    nativePreview?.port,
    nativePreview?.token,
    nativePreview?.width,
    nativePreview?.height,
    isWatching,
    isLocalPreviewPaused,
  ]);

  // Rust Media Bridge I420 Screen Share stream (WebGL shader with 2D VideoFrame fallback)
  useEffect(() => {
    if (!useRustScreenStream || !rustScreenStream?.url) {
      setHasRustScreenFrame(false);
      return;
    }

    const controller = new AbortController();
    void renderI420StreamToCanvas(
      rustScreenStream.url,
      () => fullscreenCanvasRef.current || rustScreenCanvasRef.current,
      controller.signal,
      () => setHasRustScreenFrame(true)
    );

    return () => {
      controller.abort();
    };
  }, [useRustScreenStream, rustScreenStream?.url]);

  // Rust Media Bridge I420 Camera stream (WebGL shader with 2D VideoFrame fallback)
  useEffect(() => {
    if (!useRustCameraStream || !rustCameraStream?.url) {
      setHasRustCameraFrame(false);
      return;
    }

    const controller = new AbortController();
    void renderI420StreamToCanvas(
      rustCameraStream.url,
      () => fullscreenCanvasRef.current || rustCameraCanvasRef.current,
      controller.signal,
      () => setHasRustCameraFrame(true)
    );

    return () => {
      controller.abort();
    };
  }, [useRustCameraStream, rustCameraStream?.url]);

  // Handle Screen Share video track attachment and LiveKit subscription
  useEffect(() => {
    if (useLocalNativePreview || rustScreenStream) {
      if (useLocalNativePreview && screenPub instanceof RemoteTrackPublication) {
        try {
          screenPub.setSubscribed(false);
        } catch {}
      }
      return;
    }

    const el = videoRef.current;
    if (isWatching && !isLocalPreviewPaused && hasScreenVideoTrack && screenPub?.track && el) {
      attachVideoTrack(el, screenPub.track);
    }

    if (screenPub instanceof RemoteTrackPublication) {
      try {
        if (!screenPub.isSubscribed) screenPub.setSubscribed(true);
        screenPub.setEnabled(isWatching);
        if (isWatching) screenPub.setVideoQuality(VideoQuality.HIGH);
      } catch (err) {
        console.warn('[ParticipantCard] Error setting screenPub enabled state:', err);
      }
    }

    return () => {
      if (el && screenPub?.track) {
        try {
          screenPub.track.detach(el);
        } catch {}
      }
    };
  }, [screenPub?.track, screenPub?.trackSid, hasScreenVideoTrack, isWatching, isLocalPreviewPaused, useLocalNativePreview]);

  // Handle Camera track attachment
  useEffect(() => {
    if (rustCameraStream) return;
    const el = cameraRef.current;
    if (hasCameraVideoTrack && cameraPub?.track && el) {
      attachVideoTrack(el, cameraPub.track);
    }

    if (cameraPub instanceof RemoteTrackPublication) {
      try {
        cameraPub.setSubscribed(true);
      } catch {}
    }

    return () => {
      if (el && cameraPub?.track) {
        try {
          cameraPub.track.detach(el);
        } catch {}
      }
    };
  }, [cameraPub?.track, hasCameraVideoTrack, cameraPub]);

  const handleToggleWatch = (watch: boolean, mode: 'exclusive' | 'additive' = 'exclusive') => {
    if (watch) {
      if (onWatchStream) {
        void onWatchStream(participant.identity, mode);
      } else if (watchParticipant) {
        watchParticipant(participant.identity, mode);
      } else {
        setWatchedParticipant(participant.identity);
      }
    } else {
      if (unwatchParticipant) {
        unwatchParticipant(participant.identity);
      } else {
        setWatchedParticipant(null);
      }
    }
  };

  const toggleFullscreen = () => {
    setIsFullscreen((prev) => !prev);
  };

  const handleContextMenu = (e: React.MouseEvent) => {
    e.preventDefault();
    e.stopPropagation();
    if (!user) return;

    const cardContextType = voiceType === 'guild' ? 'guild' : (voiceType === 'group' ? 'dm_group' : (voiceType === 'dm' ? 'dm' : (activeGuild ? 'guild' : 'voice')));
    handleUserContextMenu(e, resolvedUser || targetUser, {
      onOpenUserProfile,
      onOpenDM,
      isMe: isLocal,
      isVoiceActive: true,
      isVoiceMuted: isServerMuted,
      isVoiceDeafened: isServerDeafened,
      isScreenSharing,
      voiceChannelId: voiceType === 'guild' ? (currentChannelId || undefined) : undefined,
      contextType: cardContextType,
      groupId: voiceType === 'group' ? (dmGroupId || useDMGroupStore.getState().activeGroup?.id) : undefined,
    });
  };

  if (avatarOnly) {
    return (
      <>
        <div
          ref={containerRef}
          onContextMenu={handleContextMenu}
          className="relative flex items-center justify-center cursor-pointer select-none group"
        >
          <div
            className={`w-20 h-20 sm:w-24 sm:h-24 rounded-full overflow-hidden flex items-center justify-center font-bold text-2xl text-white bg-surface-700 transition-all duration-150 ${
              isSpeaking
                ? 'ring-[3px] ring-[#23a55a] shadow-[0_0_16px_rgba(35,165,90,0.45)]'
                : 'ring-2 ring-white/10 group-hover:ring-white/25'
            }`}
          >
            {avatarUrl ? (
              <img
                src={formatAssetUrl(avatarUrl)}
                alt={displayName}
                draggable={false}
                onDragStart={(e) => e.preventDefault()}
                style={{ userSelect: 'none' }}
                className="w-full h-full object-cover pointer-events-none select-none"
              />
            ) : (
              <span>{displayName?.[0]?.toUpperCase() || 'U'}</span>
            )}
          </div>

          {(isMuted || isParticipantDeafened) && (
            <div
              className="absolute -bottom-0.5 -right-0.5 w-6 h-6 rounded-full bg-[#111214] border-2 border-background-darkest flex items-center justify-center text-dnd shadow-md"
            >
              {isParticipantDeafened ? (
                <HeadphonesOff className="w-3.5 h-3.5" />
              ) : (
                <MicOff className="w-3.5 h-3.5" />
              )}
            </div>
          )}
        </div>

        <ContextMenu menu={menu} onClose={closeContextMenu} />
      </>
    );
  }

  return (
    <>
      <div
        ref={containerRef}
        onContextMenu={handleContextMenu}
        onClick={() => {
          if (onClick) {
            onClick();
          }
        }}
        onDoubleClick={(e) => {
          e.stopPropagation();
          if ((isScreenSharing && isWatching) || hasCameraVideoTrack) {
            toggleFullscreen();
          }
        }}
        style={{
          backgroundColor:
            (isScreenSharing && isWatching) || hasCameraVideoTrack
              ? '#000000'
              : isScreenSharing
              ? '#1e1f22'
              : dominantBg,
        }}
        className={`relative rounded-2xl overflow-hidden flex flex-col items-center justify-center w-full h-full min-h-0 aspect-video border-2 transition-all duration-150 group cursor-pointer ${
          isSpeaking
            ? 'border-[#23a55a] shadow-[0_0_12px_rgba(35,165,90,0.35)] ring-1 ring-[#23a55a]'
            : 'border-transparent hover:border-white/10'
        }`}
      >
        {/* 1. If screen sharing and watching: render live screen video container (or paused gray notice when local app is unfocused) */}
        {isScreenSharing && isWatching ? (
          isLocalPreviewPaused ? (
            <div className="relative w-full h-full flex flex-col items-center justify-center gap-2.5 p-4 text-center bg-neutral-800/95 select-none">
              <div className="w-11 h-11 rounded-2xl bg-white/5 border border-white/10 flex items-center justify-center text-gray-300">
                <Monitor className="w-5 h-5" />
              </div>
              <span className="text-xs sm:text-sm font-medium text-gray-200">
                Compartilhamento de tela em andamento
              </span>
            </div>
          ) : (
            <div className="relative w-full h-full flex items-center justify-center bg-black">
              {useLocalNativePreview ? (
                <>
                  <canvas
                    ref={localPreviewCanvasRef}
                    className={`w-full h-full object-contain bg-black transition-opacity duration-200 ${
                      hasNativePreviewFrame ? 'opacity-100' : 'opacity-0 absolute inset-0 pointer-events-none'
                    }`}
                  />
                  {!hasNativePreviewFrame && (
                    <div className="flex flex-col items-center justify-center gap-2.5 p-4 text-center">
                      <div className="w-8 h-8 border-2 border-brand-500 border-t-transparent rounded-full animate-spin" />
                      <span className="text-xs font-medium text-gray-300">Carregando preview local...</span>
                    </div>
                  )}
                </>
              ) : rustScreenStream ? (
                <>
                  <canvas
                    ref={rustScreenCanvasRef}
                    className={`w-full h-full object-contain bg-black transition-opacity duration-200 ${
                      hasRustScreenFrame ? 'opacity-100' : 'opacity-0 absolute inset-0 pointer-events-none'
                    }`}
                  />
                  {!hasRustScreenFrame && (
                    <div className="flex flex-col items-center justify-center gap-2.5 p-4 text-center">
                      <div className="w-8 h-8 border-2 border-brand-500 border-t-transparent rounded-full animate-spin" />
                      <span className="text-xs font-medium text-gray-300">Carregando transmissão...</span>
                    </div>
                  )}
                </>
              ) : (
                <>
                  <video
                    ref={videoRef}
                    autoPlay
                    playsInline
                    muted
                    className={`w-full h-full object-contain bg-black transition-opacity duration-200 ${
                      hasScreenVideoTrack ? 'opacity-100' : 'opacity-0 absolute inset-0 pointer-events-none'
                    }`}
                  />
                  {!hasScreenVideoTrack && (
                    <div className="flex flex-col items-center justify-center gap-2.5 p-4 text-center">
                      <div className="w-8 h-8 border-2 border-brand-500 border-t-transparent rounded-full animate-spin" />
                      <span className="text-xs font-medium text-gray-300">Carregando transmissão...</span>
                    </div>
                  )}
                </>
              )}
            </div>
          )
        ) : hasCameraVideoTrack ? (
          /* 2. WebCam Video Stream */
          <>
            {rustCameraStream ? (
              <canvas
                ref={rustCameraCanvasRef}
                className={`w-full h-full object-cover bg-black transition-opacity duration-200 ${
                  hasRustCameraFrame ? 'opacity-100' : 'opacity-0'
                }`}
              />
            ) : (
              <video
                ref={(el) => {
                  cameraRef.current = el;
                  if (el && cameraPub?.track && !cameraPub.isMuted) {
                    attachVideoTrack(el, cameraPub.track);
                  }
                }}
                autoPlay
                playsInline
                muted
                className="w-full h-full object-cover bg-black"
              />
            )}
            <div className={`absolute ${isCompact ? 'top-1 right-1' : 'top-3 right-3'} p-1 rounded-lg bg-black/60 backdrop-blur-sm text-brand-400 z-10`}>
              <Video className={isCompact ? 'w-2.5 h-2.5' : 'w-3.5 h-3.5'} />
            </div>
          </>
        ) : isScreenSharing && !isWatching ? (
          /* 3. Screen sharing active but user is NOT watching */
          <div className={`flex items-center justify-center text-center ${isCompact ? 'p-2' : 'p-4'}`}>
            <div className="flex items-center justify-center gap-1.5">
              <ModalButton
                htmlType="button"
                type="secondary"
                size={isCompact ? 'small' : 'large'}
                onClick={(e) => {
                  e.stopPropagation();
                  handleToggleWatch(true, 'exclusive');
                }}
                title="Assistir esta transmissão"
              >
                Assistir Transmissão
              </ModalButton>

              {hasAnyActiveWatch && (
                <ModalButton
                  htmlType="button"
                  type="secondary"
                  size={isCompact ? 'small' : 'large'}
                  svgOnly
                  onClick={(e) => {
                    e.stopPropagation();
                    handleToggleWatch(true, 'additive');
                  }}
                  title="Assistir junto com as outras telas"
                >
                  <Eye className="w-4 h-4 text-brand-400" />
                </ModalButton>
              )}
            </div>
          </div>
        ) : (
          /* 4. Default Voice Participant Avatar View */
          <div className="flex flex-col items-center justify-center pointer-events-none select-none">
            <div className={`${
              isCompact
                ? 'w-12 h-12 sm:w-14 sm:h-14 text-base sm:text-lg shadow-sm'
                : 'w-16 h-16 sm:w-20 sm:h-20 md:w-24 md:h-24 text-xl sm:text-2xl shadow-xl'
            } rounded-full overflow-hidden flex items-center justify-center font-bold text-white select-none bg-black/20 pointer-events-none`}>
              {avatarUrl ? (
                <img
                  src={formatAssetUrl(avatarUrl)}
                  alt={displayName}
                  draggable={false}
                  onDragStart={(e) => e.preventDefault()}
                  style={{ userSelect: 'none' }}
                  className="w-full h-full object-cover pointer-events-none select-none"
                />
              ) : (
                <span>{displayName?.[0]?.toUpperCase() || 'U'}</span>
              )}
            </div>
          </div>
        )}

        {/* Top Right Unified Action Controls Bar (Hover, only for remote participants and not compact) */}
        {!isLocal && !isCompact && (
          <div className={`absolute top-3 right-3 flex items-center gap-1.5 z-30 transition-opacity bg-black/75 backdrop-blur-md px-2 py-1 rounded-xl border border-white/10 shadow-lg ${showVolumeSlider ? 'opacity-100' : 'opacity-0 group-hover:opacity-100'}`}>
            {/* Fullscreen Button for Screen Share OR Camera Stream */}
            {((isScreenSharing && isWatching) || hasCameraVideoTrack) && (
              <button
                type="button"
                onClick={(e) => {
                  e.stopPropagation();
                  toggleFullscreen();
                }}
                className="p-1 text-gray-300 hover:text-white rounded hover:bg-white/10 transition-colors cursor-pointer"
                aria-label="Tela cheia"
              >
                <Maximize2 className="w-3.5 h-3.5" />
              </button>
            )}

            {/* Volume Sliders for Remote participants */}
            <ParticipantVolumePopover
              userId={participant.identity}
              showStreamSlider={isScreenSharing}
              size="sm"
              onOpenChange={setShowVolumeSlider}
            />
          </div>
        )}

        {/* Bottom-left Name Pill */}
        <div className={`absolute ${
          isCompact
            ? 'bottom-2 left-2 px-2 py-0.5 text-[11px] bg-[#111214]'
            : 'bottom-2.5 left-2.5 px-2.5 py-1 text-xs bg-[#111214]/85 backdrop-blur-md'
        } rounded-md flex items-center gap-1.5 font-semibold text-white shadow max-w-[85%] z-20 pointer-events-none ${
          showNamePill ? 'opacity-100' : 'md:opacity-0'
        } transition-opacity duration-150`}>
          <span className="truncate">{displayName}</span>
          {(isMuted || isParticipantDeafened) && (
            isParticipantDeafened ? (
              <HeadphonesOff className={`${isCompact ? 'w-3 h-3' : 'w-3.5 h-3.5'} text-dnd flex-shrink-0`} />
            ) : (
              <MicOff className={`${isCompact ? 'w-3 h-3' : 'w-3.5 h-3.5'} text-dnd flex-shrink-0`} />
            )
          )}
        </div>
      </div>

      <FullscreenVideoOverlay
        isOpen={isFullscreen}
        onClose={() => setIsFullscreen(false)}
        userId={participant.identity}
        displayName={displayName}
        avatarUrl={avatarUrl}
        isLocal={isLocal}
        showLiveBadge={isScreenSharing}
        canStopWatching={!isLocal && isScreenSharing && isWatching}
        onStopWatching={() => handleToggleWatch(false)}
        canStopScreenShare={isLocal && isScreenSharing && isWatching}
        onStopScreenShare={stopScreenShare}
        showStreamVolumeSlider={isScreenSharing}
        useCanvas={useLocalNativePreview || useRustScreenStream || useRustCameraStream}
        canvasRef={fullscreenCanvasRef}
        videoTrack={(isScreenSharing && isWatching && screenPub?.track) || (hasCameraVideoTrack && cameraPub?.track)}
        videoMuted
        onContextMenu={handleContextMenu}
        onOpenScreenShare={onOpenScreenShare}
      />

      <ContextMenu menu={menu} onClose={closeContextMenu} />
    </>
  );
};

