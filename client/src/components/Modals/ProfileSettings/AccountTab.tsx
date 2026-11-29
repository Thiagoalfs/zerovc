import React from 'react';
import { User as UserType } from '../../../types';
import { MODAL_CATEGORY_SUBTITLE_CLASS } from '../../../constants/modalTypography';
import { ModalButton } from '@/components/ui/modal-button';
import { EditPencilOverlay } from '../../Common/EditPencilOverlay';

interface AccountTabProps {
  user: UserType;
  effectiveBannerSrc: string;
  effectiveAvatarSrc: string;
  customStatus: string;
  bio: string;
  onTriggerBannerUpload: () => void;
  onTriggerAvatarUpload: () => void;
  onOpenEditDisplayName: () => void;
  onCustomStatusChange: (value: string) => void;
  onBioChange: (value: string) => void;
  onSubmitBioAndStatus: (e: React.FormEvent) => void;
}

export const AccountTab: React.FC<AccountTabProps> = ({
  user,
  effectiveBannerSrc,
  effectiveAvatarSrc,
  customStatus,
  bio,
  onTriggerBannerUpload,
  onTriggerAvatarUpload,
  onOpenEditDisplayName,
  onCustomStatusChange,
  onBioChange,
  onSubmitBioAndStatus,
}) => {
  return (
    <div className="space-y-5 animate-in fade-in">
      {/* Profile Top Banner Card with Clickable Banner & Avatar Upload */}
      <div className="rounded-3xl overflow-hidden bg-background-darker border border-white/5 shadow-lg relative">
        {/* Banner (Interactive / Click to Upload) */}
        <div
          role="button"
          tabIndex={0}
          aria-label="Alterar imagem de banner do perfil"
          onKeyDown={(e) => {
            if (e.key === 'Enter' || e.key === ' ') onTriggerBannerUpload();
          }}
          className="w-full h-28 sm:h-32 bg-gradient-to-r from-brand-600 via-purple-600 to-indigo-600 relative group cursor-pointer bg-cover bg-center flex-shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand-400"
          style={{ backgroundImage: effectiveBannerSrc ? `url(${effectiveBannerSrc})` : undefined }}
          onClick={onTriggerBannerUpload}
        >
          <EditPencilOverlay variant="top-right" />
        </div>

        {/* Header Row: Avatar + Name */}
        <div className="px-6 pb-4 pt-0 bg-background-darker">
          <div className="flex items-end gap-4 -mt-12">
            {/* Avatar (Interactive / Click to Upload) */}
            <div
              role="button"
              tabIndex={0}
              aria-label="Alterar imagem de avatar do perfil"
              onKeyDown={(e) => {
                if (e.key === 'Enter' || e.key === ' ') onTriggerAvatarUpload();
              }}
              className="w-24 h-24 rounded-full border-4 border-background-darker bg-brand-500 overflow-hidden shadow-2xl flex-shrink-0 flex items-center justify-center text-white font-bold text-3xl relative group cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand-400"
              onClick={onTriggerAvatarUpload}
            >
              {effectiveAvatarSrc ? (
                <img
                  src={effectiveAvatarSrc}
                  alt={`Avatar de ${user.display_name || user.username}`}
                  className="w-full h-full object-cover"
                />
              ) : (
                <span>{user.display_name?.[0]?.toUpperCase() || user.username[0].toUpperCase()}</span>
              )}

              <EditPencilOverlay variant="center" roundedClass="rounded-full" />
            </div>

            {/* Name & Username tag cleanly aligned in dark area */}
            <div className="pt-2 pb-0.5 min-w-0">
              <h4 className="text-lg font-bold text-white leading-tight tracking-tight truncate">
                {user.display_name || user.username}
              </h4>
              <span className="text-xs text-gray-400 font-mono font-medium block mt-0.5">
                @{user.username}
              </span>
            </div>
          </div>
        </div>

        {/* Group 1: Informações do Perfil */}
        <div className="px-6 pb-5 pt-3 space-y-4 border-t border-white/5">
          {/* Display Name (Nome de Exibição) row */}
          <div className="flex items-center justify-between gap-4">
            <span className={MODAL_CATEGORY_SUBTITLE_CLASS}>Nome de Exibição</span>
            <div className="flex items-center gap-3 flex-wrap justify-end">
              <span className="text-xs font-semibold text-white">
                {user.display_name || user.username}
              </span>
              <ModalButton
                type="secondary"
                size="small"
                aria-label="Editar nome de exibição"
                onClick={onOpenEditDisplayName}
              >
                Editar
              </ModalButton>
            </div>
          </div>

          {/* Recado / Status Personalizado & Sobre Mim (Bio) */}
          <form onSubmit={onSubmitBioAndStatus} className="space-y-4">
            <div>
              <label className={`${MODAL_CATEGORY_SUBTITLE_CLASS} mb-1.5`}>
                Recado / Status Personalizado
              </label>
              <input
                type="text"
                value={customStatus}
                onChange={(e) => onCustomStatusChange(e.target.value)}
                placeholder="Definir um status personalizado..."
                maxLength={128}
                className="w-full bg-background-darkest border border-white/10 rounded-xl px-3.5 py-2 text-xs text-gray-100 placeholder-gray-500 focus:outline-none focus:border-brand-500"
              />
            </div>

            <div>
              <div className="flex items-center justify-between mb-1.5">
                <label className={MODAL_CATEGORY_SUBTITLE_CLASS}>Sobre Mim (Bio)</label>
                <span className="text-[10px] text-gray-400 font-medium">{bio.length}/255</span>
              </div>
              <textarea
                value={bio}
                onChange={(e) => onBioChange(e.target.value)}
                placeholder="Escreva algo sobre você..."
                rows={3}
                maxLength={255}
                className="w-full bg-background-darkest border border-white/10 rounded-xl p-3 text-xs text-gray-100 placeholder-gray-500 focus:outline-none focus:border-brand-500 resize-none leading-relaxed"
              />
            </div>
          </form>
        </div>
      </div>
    </div>
  );
};
