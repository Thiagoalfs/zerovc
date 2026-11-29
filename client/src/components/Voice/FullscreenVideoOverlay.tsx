import React, { useCallback, useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { EyeOff, Minimize2, Monitor } from 'lucide-react';
import { isDesktop } from '../../lib/desktopBridge';
import { formatAssetUrl } from '../../lib/api';
import { useVoiceStore } from '../../stores/voiceStore';
import { VoiceControlBar } from './VoiceControlBar';
import { ParticipantVolumePopover } from './ParticipantVolumePopover';

export function attachVideoTrack(el: HTMLVideoElement | null, track: any) {
  if (!el || !track) return;
  try {
    track.attach(el);
    const receiver = track?.receiver as
      | (RTCRtpReceiver & { playoutDelayHint?: number; jitterBufferTarget?: number })
      | undefined;
    if (receiver) {
      if ('playoutDelayHint' in receiver) receiver.playoutDelayHint = 0;
      if ('jitterBufferTarget' in receiver) receiver.jitterBufferTarget = 0;
    }
    el.play().catch(() => {});
  } catch (err) {
    console.warn('[Voice] Error attaching video track:', err);
  }
}

interface FullscreenVideoOverlayProps {
  isOpen: boolean;
  onClose: () => void;
  userId?: string;
  displayName: string;
  avatarUrl?: string | null;
  isLocal?: boolean;
  showLiveBadge?: boolean;
  canStopWatching?: boolean;
  onStopWatching?: () => void;
  canStopScreenShare?: boolean;
  onStopScreenShare?: () => void;
  showStreamVolumeSlider?: boolean;
  useCanvas?: boolean;
  canvasRef?: React.RefObject<HTMLCanvasElement>;
  videoTrack?: any;
  videoMuted?: boolean;
  onContextMenu?: (e: React.MouseEvent) => void;
  onOpenScreenShare?: () => void;
}

export const FullscreenVideoOverlay: React.FC<FullscreenVideoOverlayProps> = ({
  isOpen,
  onClose,
  userId,
  displayName,
  avatarUrl,
  isLocal = false,
  showLiveBadge = false,
  canStopWatching = false,
  onStopWatching,
  canStopScreenShare = false,
  onStopScreenShare,
  showStreamVolumeSlider = false,
  useCanvas = false,
  canvasRef,
  videoTrack,
  videoMuted = true,
  onContextMenu,
  onOpenScreenShare,
}) => {
  const isElectron = isDesktop();
  const isVoiceConnected = useVoiceStore((s) => s.isConnected);
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const [areControlsVisible, setAreControlsVisible] = useState(true);
  const controlsTimeoutRef = useRef<NodeJS.Timeout | null>(null);

  const resetControlsInactivityTimer = useCallback(() => {
    setAreControlsVisible(true);
    if (controlsTimeoutRef.current) {
      clearTimeout(controlsTimeoutRef.current);
    }
    controlsTimeoutRef.current = setTimeout(() => {
      setAreControlsVisible(false);
    }, 10000);
  }, []);

  useEffect(() => {
    if (!isVoiceConnected && isOpen) {
      onClose();
    }
  }, [isVoiceConnected, isOpen, onClose]);

  useEffect(() => {
    if (!isOpen) return;
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        onClose();
      }
    };
    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, [isOpen, onClose]);

  useEffect(() => {
    if (!isOpen) {
      if (controlsTimeoutRef.current) {
        clearTimeout(controlsTimeoutRef.current);
        controlsTimeoutRef.current = null;
      }
      return;
    }

    resetControlsInactivityTimer();
    const handleActivity = () => resetControlsInactivityTimer();

    window.addEventListener('mousemove', handleActivity, { passive: true });
    window.addEventListener('pointermove', handleActivity, { passive: true });
    window.addEventListener('touchstart', handleActivity, { passive: true });
    window.addEventListener('keydown', handleActivity, { passive: true });

    return () => {
      if (controlsTimeoutRef.current) {
        clearTimeout(controlsTimeoutRef.current);
        controlsTimeoutRef.current = null;
      }
      window.removeEventListener('mousemove', handleActivity);
      window.removeEventListener('pointermove', handleActivity);
      window.removeEventListener('touchstart', handleActivity);
      window.removeEventListener('keydown', handleActivity);
    };
  }, [isOpen, resetControlsInactivityTimer]);

  useEffect(() => {
    const el = videoRef.current;
    if (!isOpen || useCanvas || !el || !videoTrack) return;

    attachVideoTrack(el, videoTrack);
    return () => {
      try {
        videoTrack.detach(el);
      } catch {}
    };
  }, [isOpen, useCanvas, videoTrack]);

  if (!isOpen) return null;

  return createPortal(
    <div
      onContextMenu={onContextMenu}
      onDoubleClick={(e) => {
        e.stopPropagation();
        onClose();
      }}
      onMouseMove={resetControlsInactivityTimer}
      className={`fixed ${isElectron ? 'top-8' : 'top-0'} inset-x-0 bottom-0 z-[45] bg-black flex items-center justify-center select-none ${
        areControlsVisible ? 'cursor-default' : 'cursor-none'
      }`}
    >
      {useCanvas ? (
        <canvas
          ref={canvasRef}
          onContextMenu={onContextMenu}
          className="w-full h-full object-contain bg-black"
        />
      ) : (
        <video
          ref={videoRef}
          onContextMenu={onContextMenu}
          autoPlay
          playsInline
          muted={videoMuted}
          className="w-full h-full object-contain bg-black"
        />
      )}

      {/* Top Fullscreen Controls Overlay */}
      <div
        className={`absolute top-4 left-4 right-4 flex items-center justify-between z-10 transition-all duration-500 ease-out transform pointer-events-none ${
          areControlsVisible ? 'translate-y-0 opacity-100' : '-translate-y-16 opacity-0'
        }`}
      >
        <div className="flex items-center gap-2 bg-black/75 backdrop-blur-md px-3 py-1.5 rounded-xl border border-white/10 shadow-lg pointer-events-auto">
          <div className="w-5 h-5 rounded-full bg-brand-500 flex items-center justify-center text-[10px] font-bold text-white overflow-hidden">
            {avatarUrl ? (
              <img
                src={formatAssetUrl(avatarUrl)}
                alt=""
                draggable={false}
                onDragStart={(e) => e.preventDefault()}
                style={{ userSelect: 'none' }}
                className="w-full h-full object-cover pointer-events-none select-none"
              />
            ) : (
              displayName?.[0]?.toUpperCase() || 'U'
            )}
          </div>
          <span className="text-sm font-semibold text-white">{displayName}</span>
          {showLiveBadge && (
            <span className="bg-brand-500 text-white text-[10px] font-bold px-2 py-0.5 rounded-md flex items-center gap-1">
              <Monitor className="w-3 h-3" /> AO VIVO
            </span>
          )}
        </div>

        <div className="flex items-center gap-2 bg-black/75 backdrop-blur-md px-2 py-1.5 rounded-xl border border-white/10 shadow-lg pointer-events-auto">
          {canStopWatching && onStopWatching && (
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                onClose();
                onStopWatching();
              }}
              className="p-1.5 text-gray-300 hover:text-white rounded-lg hover:bg-white/10 text-xs flex items-center gap-1.5 font-medium transition-colors cursor-pointer"
              aria-label="Parar de assistir transmissão"
            >
              <EyeOff className="w-4 h-4" />
              <span className="text-xs">Parar de Ver</span>
            </button>
          )}

          {canStopScreenShare && onStopScreenShare && (
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                onClose();
                onStopScreenShare();
              }}
              className="p-1.5 text-dnd hover:bg-dnd/20 rounded-lg text-xs flex items-center gap-1.5 font-medium transition-colors cursor-pointer"
              aria-label="Encerrar compartilhamento"
            >
              <Monitor className="w-4 h-4" />
              <span className="text-xs">Parar Live</span>
            </button>
          )}

          <button
            type="button"
            onClick={(e) => {
              e.stopPropagation();
              onClose();
            }}
            className="p-1.5 text-gray-300 hover:text-white rounded-lg hover:bg-white/10 transition-colors cursor-pointer flex items-center justify-center text-xs"
            aria-label="Sair da tela cheia (ESC)"
          >
            <Minimize2 className="w-4 h-4" />
          </button>

          {!isLocal && userId && (
            <ParticipantVolumePopover
              userId={userId}
              showStreamSlider={showStreamVolumeSlider}
              size="md"
            />
          )}
        </div>
      </div>

      {/* Bottom Floating Voice Control Bar */}
      <div
        className={`absolute bottom-6 left-1/2 -translate-x-1/2 z-20 transition-all duration-500 ease-out transform ${
          areControlsVisible
            ? 'translate-y-0 opacity-100 pointer-events-auto'
            : 'translate-y-24 opacity-0 pointer-events-none'
        }`}
      >
        <VoiceControlBar onOpenScreenShare={onOpenScreenShare} onDisconnect={onClose} />
      </div>
    </div>,
    document.body
  );
};
