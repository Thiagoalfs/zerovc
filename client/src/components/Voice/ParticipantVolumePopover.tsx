import React, { useState } from 'react';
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
  const currentUVol = useVoiceStore((s) => s.userVolumes[userId] ?? 1);
  const currentSVol = useVoiceStore((s) => s.streamVolumes[userId] ?? 1);

  const setOpen = (next: boolean) => {
    setIsOpen(next);
    onOpenChange?.(next);
  };

  const isMutedVolume = currentUVol === 0 && (!showStreamSlider || currentSVol === 0);
  const isSm = size === 'sm';

  return (
    <div className="relative flex items-center">
      <button
        type="button"
        onClick={(e) => {
          e.stopPropagation();
          setOpen(!isOpen);
        }}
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

      {isOpen && (
        <>
          <div
            className="fixed inset-0 z-40"
            onClick={(e) => {
              e.preventDefault();
              e.stopPropagation();
              setOpen(false);
            }}
          />
          <div
            className={`absolute right-0 top-full mt-2 z-50 bg-background-darkest border border-white/10 p-3 rounded-2xl shadow-2xl ${
              isSm ? 'w-56' : 'w-60'
            } flex flex-col gap-2.5 animate-in fade-in zoom-in-95 pointer-events-auto`}
            onClick={(e) => e.stopPropagation()}
            onMouseDown={(e) => e.stopPropagation()}
          >
            <UserVolumeSlider userId={userId} label="Volume de Voz" className="p-0" />
            {showStreamSlider && (
              <div className="pt-2 border-t border-white/10">
                <StreamVolumeSlider userId={userId} label="Volume da Transmissão" className="p-0" />
              </div>
            )}
          </div>
        </>
      )}
    </div>
  );
};
