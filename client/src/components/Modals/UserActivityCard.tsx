import React from 'react';
import {
  Gamepad2,
  Music,
  Tv,
  Radio,
  Trophy,
  Sparkles,
  Volume2,
} from 'lucide-react';
import { formatAssetUrl } from '../../lib/api';
import {
  DisplayedActivity,
  getActivityColorClass,
  useActivityElapsedTime,
} from '../../utils/userActivity';
import { MODAL_CATEGORY_SUBTITLE_CLASS } from '@/constants/modalTypography';

interface UserActivityCardProps {
  activity: DisplayedActivity | null | undefined;
  userId?: string;
  size?: 'sm' | 'md';
}

export const UserActivityCard: React.FC<UserActivityCardProps> = ({
  activity,
  userId,
  size = 'sm',
}) => {
  const elapsedTime = useActivityElapsedTime(activity ?? null, userId);

  if (!activity) return null;

  const isSm = size === 'sm';
  const iconSizeClass = isSm ? 'w-5 h-5' : 'w-6 h-6';
  const boxSizeClass = isSm ? 'w-10 h-10' : 'w-11 h-11';

  return (
    <div className="space-y-1.5 animate-in fade-in">
      <span
        className={
          isSm
            ? MODAL_CATEGORY_SUBTITLE_CLASS
            : 'text-[11px] font-bold text-gray-400 uppercase tracking-wider block'
        }
      >
        {activity.header || 'Atividade'}
      </span>
      <div className="flex items-center gap-3 py-1">
        {activity.icon_url ? (
          <img
            src={formatAssetUrl(activity.icon_url)}
            alt=""
            className={`${boxSizeClass} rounded-xl object-cover shrink-0`}
          />
        ) : (
          <div
            className={`${boxSizeClass} rounded-xl bg-white/5 border border-white/10 flex items-center justify-center shrink-0`}
          >
            {activity.kind === 'game' ? (
              <Gamepad2 className={`${iconSizeClass} text-emerald-400`} />
            ) : activity.kind === 'music' ? (
              <Music className={`${iconSizeClass} text-emerald-400`} />
            ) : activity.kind === 'call' ? (
              <Volume2 className={`${iconSizeClass} text-emerald-400 animate-pulse`} />
            ) : activity.type === 'watching' ? (
              <Tv className={`${iconSizeClass} text-indigo-400`} />
            ) : activity.type === 'streaming' ? (
              <Radio className={`${iconSizeClass} text-purple-400`} />
            ) : activity.type === 'competing' ? (
              <Trophy className={`${iconSizeClass} text-amber-400`} />
            ) : (
              <Sparkles className={`${iconSizeClass} text-brand-400`} />
            )}
          </div>
        )}

        <div className="min-w-0 flex-1 flex flex-col justify-center">
          <div
            className={`${
              isSm ? 'text-xs gap-1' : 'text-sm gap-1.5'
            } font-bold text-white truncate flex items-center`}
          >
            {activity.emoji && <span>{activity.emoji}</span>}
            <span>{activity.name}</span>
          </div>
          {elapsedTime && (
            <div
              className={`${
                isSm ? 'text-[10.5px]' : 'text-xs'
              } truncate font-medium ${
                activity.kind === 'game' ? 'text-gray-400' : getActivityColorClass(activity)
              }`}
            >
              {elapsedTime}
            </div>
          )}
          {activity.details && (
            <div
              className={`${
                isSm ? 'text-[11px]' : 'text-xs font-medium'
              } text-gray-300 truncate mt-0.5`}
            >
              {activity.details}
            </div>
          )}
          {activity.state && !elapsedTime && (
            <div
              className={`${
                isSm ? 'text-[10px]' : 'text-xs'
              } text-gray-400 truncate mt-0.5`}
            >
              {activity.state}
            </div>
          )}
        </div>
      </div>
    </div>
  );
};
