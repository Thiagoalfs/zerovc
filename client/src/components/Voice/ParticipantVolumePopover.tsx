import React, { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { Volume2, VolumeX } from 'lucide-react';
import { useVoiceStore } from '../../stores/voiceStore';
import { UserVolumeSlider, StreamVolumeSlider } from './VolumeSliders';

interface ParticipantVolumePopoverProps {
  userId: string;
  showStreamSlider?: boolean;
  size?: 'sm' | 'md';
  onOpenChange?: (open: boolean) => void;
}

export const ParticipantVolumePopover: React.FC<ParticipantVolumePopoverProps> = ({
  userId,
  showStreamSlider = false,
  size = 'sm',
  onOpenChange,
}) => {
  const [isOpen, setIsOpen] = useState(false);
  const buttonRef = useRef<HTMLButtonElement | null>(null);
  const [coords, setCoords] = useState<{ top: number; left: number }>({ top: 0, left: 0 });
  const currentUVol = useVoiceStore((s) => s.userVolumes[userId] ?? 1);
  const currentSVol = useVoiceStore((s) => s.streamVolumes[userId] ?? 1);

  const setOpen = (next: boolean) => {
    setIsOpen(next);
    onOpenChange?.(next);
  };

  const isMutedVolume = currentUVol === 0 && (!showStreamSlider || currentSVol === 0);
  const isSm = size === 'sm';
  const menuWidth = isSm ? 224 : 240;

  const updatePosition = useCallback(() => {
    const btn = buttonRef.current;
    if (!btn) return;
    const rect = btn.getBoundingClientRect();
    const estimatedHeight = showStreamSlider ? 156 : 86;
    const margin = 8;

    let left = rect.right - menuWidth;
    left = Math.max(margin, Math.min(left, window.innerWidth - menuWidth - margin));

    let top = rect.bottom + 8;
    if (top + estimatedHeight > window.innerHeight - margin) {
      top = Math.max(margin, rect.top - estimatedHeight - 8);
    }

    setCoords({ top, left });
  }, [menuWidth, showStreamSlider]);

  useLayoutEffect(() => {
    if (!isOpen) return;
    updatePosition();
  }, [isOpen, updatePosition]);

  useEffect(() => {
    if (!isOpen) return;
    const handleReposition = () => updatePosition();
    window.addEventListener('resize', handleReposition);
    window.addEventListener('scroll', handleReposition, true);
    return () => {
      window.removeEventListener('resize', handleReposition);
      window.removeEventListener('scroll', handleReposition, true);
    };
  }, [isOpen, updatePosition]);

  return (
    <div className="relative flex items-center" data-no-drag="true">
      <button
        ref={buttonRef}
        type="button"
        onClick={(e) => {
          e.stopPropagation();
          setOpen(!isOpen);
        }}
        onPointerDown={(e) => e.stopPropagation()}
        className={
          isSm
            ? 'p-1 rounded text-gray-300 hover:text-white hover:bg-white/10 transition-colors cursor-pointer'
            : 'p-1.5 rounded-lg text-gray-300 hover:text-white hover:bg-white/10 transition-colors cursor-pointer flex items-center justify-center text-xs'
        }
        aria-label="Ajustar volumes"
      >
        {isMutedVolume ? (
          <VolumeX className={`${isSm ? 'w-3.5 h-3.5' : 'w-4 h-4'} text-dnd`} />
        ) : (
          <Volume2 className={isSm ? 'w-3.5 h-3.5' : 'w-4 h-4'} />
        )}
      </button>

      {isOpen &&
        typeof document !== 'undefined' &&
        createPortal(
          <>
            <div
              className="fixed inset-0 z-[10000009]"
              onClick={(e) => {
                e.preventDefault();
                e.stopPropagation();
                setOpen(false);
              }}
              onPointerDown={(e) => e.stopPropagation()}
            />
            <div
              style={{ top: `${coords.top}px`, left: `${coords.left}px`, width: `${menuWidth}px` }}
              className="fixed z-[10000010] bg-background-darkest border border-white/10 p-3 rounded-2xl shadow-2xl flex flex-col gap-2.5 animate-in fade-in zoom-in-95 pointer-events-auto"
              onClick={(e) => e.stopPropagation()}
              onMouseDown={(e) => e.stopPropagation()}
              onPointerDown={(e) => e.stopPropagation()}
            >
              <UserVolumeSlider userId={userId} label="Volume de Voz" className="p-0" />
              {showStreamSlider && (
                <div className="pt-2 border-t border-white/10">
                  <StreamVolumeSlider userId={userId} label="Volume da Transmissão" className="p-0" />
                </div>
              )}
            </div>
          </>,
          document.body
        )}
    </div>
  );
};
