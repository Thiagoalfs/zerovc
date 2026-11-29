import React, { useState, useEffect, useRef } from 'react';
import {
  X,
  LogOut,
  ArrowLeft,
  ChevronRight,
} from 'lucide-react';
import { useAuthStore } from '../../stores/authStore';
import { useSettingsStore } from '../../stores/settingsStore';
import { pushBackHandler } from '../../lib/mobileBackHandler';
import { api, formatAssetUrl } from '../../lib/api';
import { MODAL_DIALOG_TITLE_CLASS } from '../../constants/modalTypography';
import { ModalButton } from '@/components/ui/modal-button';
import { isDesktop } from '../../lib/platform';
import { AccountSubModals, AccountSubModalType } from './ProfileSettings/AccountSubModals';
import { AccountTab } from './ProfileSettings/AccountTab';
import { PrivacyTab } from './ProfileSettings/PrivacyTab';
import { AppearanceTab } from './ProfileSettings/AppearanceTab';
import { VoiceVideoTab } from './ProfileSettings/VoiceVideoTab';
import { ImageCropModal } from './ImageCropModal';
import { UnsavedChangesBar, useUnsavedGuard } from './UnsavedChangesBar';
import { ChatHeader } from '../Chat/ChatHeader';
import { KeybindSettingsView } from './KeybindSettingsView';
import { SessionsSettingsView } from './SessionsSettingsView';
import { AccessibilitySettingsView } from './AccessibilitySettingsView';
import { RegisteredGamesView } from './RegisteredGamesView';
import { ActivityPrivacySettingsView } from './ActivityPrivacySettingsView';
import { StreamerModeTab } from './ProfileSettings/StreamerModeTab';
import { useStreamerModeStore } from '../../stores/streamerModeStore';
import { NotificationsSettingsView } from './NotificationsSettingsView';
import { PreferencesSettingsView } from './PreferencesSettingsView';

export type ProfileTabId =
  | 'account'
  | 'privacy'
  | 'sessions'
  | 'registered_games'
  | 'activity_privacy'
  | 'appearance'
  | 'accessibility'
  | 'audio'
  | 'notifications'
  | 'streamer_mode'
  | 'preferences'
  | 'keybinds';

const TAB_TITLES: Record<ProfileTabId, { mobile: string; desktop: string }> = {
  account: { mobile: 'Minha Conta', desktop: 'Minha Conta e Perfil' },
  privacy: { mobile: 'Privacidade e Segurança', desktop: 'Privacidade e Segurança' },
  sessions: { mobile: 'Sessões & Dispositivos', desktop: 'Sessões Ativas e Dispositivos' },
  registered_games: { mobile: 'Jogos Registrados', desktop: 'Jogos Registrados' },
  activity_privacy: { mobile: 'Privacidade de Atividade', desktop: 'Privacidade de Atividade' },
  appearance: { mobile: 'Aparência', desktop: 'Aparência & Customização' },
  accessibility: { mobile: 'Acessibilidade', desktop: 'Central de Acessibilidade' },
  audio: { mobile: 'Voz & Vídeo', desktop: 'Voz & Vídeo' },
  notifications: { mobile: 'Notificações', desktop: 'Notificações & Sons' },
  streamer_mode: { mobile: 'Modo Streamer', desktop: 'Modo Streamer' },
  preferences: { mobile: 'Preferências', desktop: 'Preferências do Sistema' },
  keybinds: { mobile: 'Atalhos', desktop: 'Atalhos do Teclado' },
};

interface ProfileModalProps {
  isOpen: boolean;
  onClose: () => void;
  initialTab?: ProfileTabId;
}

export const ProfileModal: React.FC<ProfileModalProps> = ({ isOpen, onClose, initialTab }) => {
  const { user, updateProfile, logout } = useAuthStore();
  const reducedMotion = useSettingsStore((state) => state.reducedMotion);

  const handleLogout = async () => {
    onClose();
    await logout();
  };

  const [activeTab, setActiveTab] = useState<ProfileTabId>('account');

  // Mobile full-screen drilldown navigation state ('menu' -> 'content')
  const [mobileView, setMobileView] = useState<'menu' | 'content'>('menu');
  const isMobileDevice = typeof window !== 'undefined' && (
    /Android|iPhone|iPad|iPod|Mobile/i.test(navigator.userAgent) ||
    Boolean((window as any).Capacitor?.isNativePlatform?.() || (window as any).Capacitor !== undefined) ||
    window.innerWidth < 768
  );

  useEffect(() => {
    if (isOpen) {
      if (initialTab) {
        setActiveTab(initialTab);
        setMobileView('content');
      } else {
        setMobileView('menu');
      }
    }
  }, [isOpen, initialTab]);

  // Crop Modal State
  const [cropFile, setCropFile] = useState<File | null>(null);
  const [cropType, setCropType] = useState<'avatar' | 'banner'>('avatar');
  const [isCropOpen, setIsCropOpen] = useState(false);

  // Profile Form Fields
  const [avatarUrl, setAvatarUrl] = useState(user?.avatar_url || '');
  const [bannerUrl, setBannerUrl] = useState(user?.banner_url || '');
  const [pendingAvatar, setPendingAvatar] = useState<{ file: File; previewUrl: string } | null>(null);
  const [pendingBanner, setPendingBanner] = useState<{ file: File; previewUrl: string } | null>(null);
  const [bio, setBio] = useState(user?.bio || '');
  const [customStatus, setCustomStatus] = useState(user?.custom_status || '');
  const [status, setStatus] = useState<'online' | 'idle' | 'dnd' | 'offline'>(user?.status || 'online');
  const [isSavingBio, setIsSavingBio] = useState(false);
  const [profileSaveError, setProfileSaveError] = useState<string | null>(null);
  const [isUploadingAvatar, setIsUploadingAvatar] = useState(false);
  const [isUploadingBanner, setIsUploadingBanner] = useState(false);
  const avatarFileInputRef = useRef<HTMLInputElement>(null);
  const bannerFileInputRef = useRef<HTMLInputElement>(null);

  const [activeAccountModal, setActiveAccountModal] = useState<AccountSubModalType>(null);

  const modalContainerRef = useRef<HTMLDivElement>(null);
  const previousFocusRef = useRef<HTMLElement | null>(null);

  // Focus management: save/restore trigger focus when modal opens/closes
  useEffect(() => {
    if (isOpen) {
      previousFocusRef.current =
        document.activeElement instanceof HTMLElement ? document.activeElement : null;
      requestAnimationFrame(() => {
        if (
          modalContainerRef.current &&
          !modalContainerRef.current.contains(document.activeElement)
        ) {
          modalContainerRef.current.focus();
        }
      });
      return () => {
        previousFocusRef.current?.focus();
        previousFocusRef.current = null;
      };
    }
  }, [isOpen]);

  const hasUnsavedServerChanges = Boolean(
    isOpen &&
      user &&
      (pendingAvatar !== null ||
        pendingBanner !== null ||
        bio.trim() !== (user.bio || '').trim() ||
        customStatus.trim() !== (user.custom_status || '').trim() ||
        status !== (user.status || 'online'))
  );

  const { isShaking, attemptClose } = useUnsavedGuard(hasUnsavedServerChanges, onClose);

  // Desktop ESC key & lightweight Tab focus-trap handling
  useEffect(() => {
    if (!isOpen) return;
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        if (isCropOpen) {
          setIsCropOpen(false);
          return;
        }
        if (activeAccountModal) {
          setActiveAccountModal(null);
          return;
        }
        attemptClose();
        return;
      }

      if (e.key === 'Tab' && !isCropOpen && !activeAccountModal && modalContainerRef.current) {
        const focusables = Array.from(
          modalContainerRef.current.querySelectorAll<HTMLElement>(
            'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])'
          )
        ).filter((el) => el.offsetParent !== null);

        if (focusables.length === 0) {
          e.preventDefault();
          return;
        }

        const first = focusables[0];
        const last = focusables[focusables.length - 1];
        if (e.shiftKey) {
          if (
            document.activeElement === first ||
            !modalContainerRef.current.contains(document.activeElement)
          ) {
            e.preventDefault();
            last.focus();
          }
        } else if (
          document.activeElement === last ||
          !modalContainerRef.current.contains(document.activeElement)
        ) {
          e.preventDefault();
          first.focus();
        }
      }
    };
    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, [isOpen, attemptClose, isCropOpen, activeAccountModal]);

  // Hardware Back Button integration for mobile
  useEffect(() => {
    if (!isOpen) return;

    const unregister = pushBackHandler('profile_modal', () => {
      if (isCropOpen) {
        setIsCropOpen(false);
        return true;
      }
      if (activeAccountModal) {
        setActiveAccountModal(null);
        return true;
      }
      if (mobileView === 'content') {
        setMobileView('menu');
        return true;
      }
      attemptClose();
      return true;
    });

    return () => {
      unregister();
    };
  }, [isOpen, mobileView, isCropOpen, activeAccountModal, attemptClose]);

  // Sync user profile fields when modal opens
  useEffect(() => {
    if (isOpen && user) {
      setAvatarUrl(user.avatar_url || '');
      setBannerUrl(user.banner_url || '');
      setBio(user.bio || '');
      setCustomStatus(user.custom_status || '');
      setStatus(user.status || 'online');
      setPendingAvatar((prev) => {
        if (prev) URL.revokeObjectURL(prev.previewUrl);
        return null;
      });
      setPendingBanner((prev) => {
        if (prev) URL.revokeObjectURL(prev.previewUrl);
        return null;
      });
      setProfileSaveError(null);
    }
  }, [isOpen, user?.id]);

  // Avatar / Banner Cropping & Direct Upload
  const handleAvatarUpload = (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (!file) return;
    setCropFile(file);
    setCropType('avatar');
    setIsCropOpen(true);
    e.target.value = '';
  };

  const handleBannerUpload = (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (!file) return;
    setCropFile(file);
    setCropType('banner');
    setIsCropOpen(true);
    e.target.value = '';
  };

  const handleCropConfirmed = (croppedFile: File) => {
    setIsCropOpen(false);
    const previewUrl = URL.createObjectURL(croppedFile);
    if (cropType === 'avatar') {
      setPendingAvatar((prev) => {
        if (prev) URL.revokeObjectURL(prev.previewUrl);
        return { file: croppedFile, previewUrl };
      });
    } else {
      setPendingBanner((prev) => {
        if (prev) URL.revokeObjectURL(prev.previewUrl);
        return { file: croppedFile, previewUrl };
      });
    }
  };

  const handleRevertServerProfile = () => {
    if (!user) return;
    setBio(user.bio || '');
    setCustomStatus(user.custom_status || '');
    setStatus(user.status || 'online');
    setAvatarUrl(user.avatar_url || '');
    setBannerUrl(user.banner_url || '');
    setPendingAvatar((prev) => {
      if (prev) URL.revokeObjectURL(prev.previewUrl);
      return null;
    });
    setPendingBanner((prev) => {
      if (prev) URL.revokeObjectURL(prev.previewUrl);
      return null;
    });
    setProfileSaveError(null);
  };

  const handleSaveServerProfile = async () => {
    if (!user) return;
    setIsSavingBio(true);
    setProfileSaveError(null);
    try {
      const payload: {
        avatar_url?: string;
        banner_url?: string;
        bio?: string;
        custom_status?: string;
        status?: 'online' | 'idle' | 'dnd' | 'offline';
      } = {};

      if (pendingAvatar) {
        setIsUploadingAvatar(true);
        const res = await api.upload.avatar(pendingAvatar.file);
        payload.avatar_url = res.url;
        setAvatarUrl(res.url);
        URL.revokeObjectURL(pendingAvatar.previewUrl);
        setIsUploadingAvatar(false);
      }

      if (pendingBanner) {
        setIsUploadingBanner(true);
        const res = await api.upload.banner(pendingBanner.file);
        payload.banner_url = res.url;
        setBannerUrl(res.url);
        URL.revokeObjectURL(pendingBanner.previewUrl);
        setIsUploadingBanner(false);
      }

      if (bio.trim() !== (user.bio || '').trim()) {
        payload.bio = bio.trim();
      }
      if (customStatus.trim() !== (user.custom_status || '').trim()) {
        payload.custom_status = customStatus.trim();
      }
      if (status !== (user.status || 'online')) {
        payload.status = status;
      }

      if (Object.keys(payload).length > 0) {
        await updateProfile(payload);
      }
      setPendingAvatar(null);
      setPendingBanner(null);
    } catch (err: any) {
      console.error('Failed to save profile changes:', err);
      setProfileSaveError(err?.message || 'Erro ao salvar alterações do perfil.');
    } finally {
      setIsSavingBio(false);
      setIsUploadingAvatar(false);
      setIsUploadingBanner(false);
    }
  };

  // Save Bio & Custom Status
  const handleSaveBioAndStatus = async (e: React.FormEvent) => {
    e.preventDefault();
    await handleSaveServerProfile();
  };

  if (!isOpen || !user) return null;

  const effectiveAvatarSrc = pendingAvatar?.previewUrl || (avatarUrl ? formatAssetUrl(avatarUrl) : '');
  const effectiveBannerSrc = pendingBanner?.previewUrl || (bannerUrl ? formatAssetUrl(bannerUrl) : '');

  return (
    <div
      onClick={(e) => {
        if (e.target === e.currentTarget) attemptClose();
      }}
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/75 backdrop-blur-md p-0 md:p-4 md:pt-10 overflow-hidden animate-in fade-in"
    >
      {/* Unified Container (Full-screen on mobile, matching ServerSettingsModal on desktop) */}
      <div
        ref={modalContainerRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby="profile-modal-title"
        tabIndex={-1}
        className={`flex flex-col md:flex-row w-full h-full md:max-w-5xl md:h-[88vh] md:max-h-[92dvh] md:my-auto bg-background-dark rounded-none md:rounded-xl shadow-2xl border-0 md:border md:border-white/10 overflow-hidden text-gray-200 focus:outline-none ${reducedMotion ? '' : 'animate-in fade-in zoom-in-95 duration-150 motion-reduce:animate-none'}`}
      >
        
        {/* ======================================================== */}
        {/* MOBILE MENU VIEW (Visible only on mobile when mobileView === 'menu') */}
        {/* ======================================================== */}
        {mobileView === 'menu' && (
          <div className="flex md:hidden flex-col w-full h-full bg-background-dark overflow-hidden">
            {/* Mobile Header */}
            <div
              style={{ paddingTop: 'max(env(safe-area-inset-top, 0px), 2.75rem)' }}
              className="px-4 pb-3.5 border-b border-white/5 bg-background-darker/70 flex items-center justify-between flex-shrink-0"
            >
              <div className="flex items-center gap-3">
                <ModalButton
                  type="tertiary"
                  shape="circle"
                  size="small"
                  svgOnly
                  onClick={attemptClose}
                  aria-label="Fechar"
                  className="-ml-1 text-gray-400 hover:text-white"
                  title="Fechar"
                >
                  <X className="w-5 h-5" />
                </ModalButton>
                <h2 className={MODAL_DIALOG_TITLE_CLASS}>Configurações</h2>
              </div>
            </div>

            {/* Mobile Navigation List */}
            <div className="flex-1 overflow-y-auto p-4 space-y-5 min-h-0 overscroll-contain touch-pan-y chat-scrollbar">
              {/* User Mini Profile Card */}
              <div
                onClick={() => {
                  setActiveTab('account');
                  setMobileView('content');
                }}
                className="p-3.5 bg-background-darker rounded-2xl border border-white/5 flex items-center justify-between cursor-pointer active:bg-white/5 transition-colors shadow-sm"
              >
                <div className="flex items-center gap-3 min-w-0">
                  <div className="w-12 h-12 rounded-full bg-brand-500 overflow-hidden flex-shrink-0 flex items-center justify-center text-white font-bold text-lg shadow">
                    {effectiveAvatarSrc ? (
                      <img src={effectiveAvatarSrc} alt="" className="w-full h-full object-cover" />
                    ) : (
                      <span>{user.display_name?.[0]?.toUpperCase() || user.username[0]?.toUpperCase()}</span>
                    )}
                  </div>
                  <div className="min-w-0">
                    <h3 className="text-sm font-bold text-white truncate">{user.display_name || user.username}</h3>
                    <p className="text-xs text-gray-400 font-mono truncate">@{user.username}</p>
                  </div>
                </div>
                <ChevronRight className="w-5 h-5 text-gray-500 shrink-0" />
              </div>

              {/* Group 1: Configurações de Usuário */}
              <div className="space-y-1.5">
                <span className="text-[11px] font-bold text-gray-400 uppercase tracking-wider px-2 block">
                  Configurações de Usuário
                </span>
                <div className="bg-background-darker rounded-2xl border border-white/5 overflow-hidden divide-y divide-white/5">
                  <button
                    type="button"
                    onClick={() => {
                      setActiveTab('account');
                      setMobileView('content');
                    }}
                    className="w-full flex items-center justify-between p-3.5 text-left hover:bg-white/5 active:bg-white/10 transition-colors"
                  >
                    <div className="min-w-0">
                      <div className="text-sm font-semibold text-white">Minha Conta</div>
                      <div className="text-xs text-gray-400">Perfil, avatar, display name, dados</div>
                    </div>
                    <ChevronRight className="w-4 h-4 text-gray-500 shrink-0" />
                  </button>

                  <button
                    type="button"
                    onClick={() => {
                      setActiveTab('privacy');
                      setMobileView('content');
                    }}
                    className="w-full flex items-center justify-between p-3.5 text-left hover:bg-white/5 active:bg-white/10 transition-colors"
                  >
                    <div className="min-w-0">
                      <div className="text-sm font-semibold text-white">Privacidade e Segurança</div>
                      <div className="text-xs text-gray-400">E-mail, senha, 2FA, criptografia E2EE e dados</div>
                    </div>
                    <ChevronRight className="w-4 h-4 text-gray-500 shrink-0" />
                  </button>

                  <button
                    type="button"
                    onClick={() => {
                      setActiveTab('sessions');
                      setMobileView('content');
                    }}
                    className="w-full flex items-center justify-between p-3.5 text-left hover:bg-white/5 active:bg-white/10 transition-colors"
                  >
                    <div className="min-w-0">
                      <div className="text-sm font-semibold text-white">Dispositivos & Sessões</div>
                      <div className="text-xs text-gray-400">Aparelhos conectados, encerrar sessões</div>
                    </div>
                    <ChevronRight className="w-4 h-4 text-gray-500 shrink-0" />
                  </button>
                </div>
              </div>

              {/* Group: Configurações de Atividade */}
              <div className="space-y-1.5">
                <span className="text-[11px] font-bold text-gray-400 uppercase tracking-wider px-2 block">
                  Configurações de Atividade
                </span>
                <div className="bg-background-darker rounded-2xl border border-white/5 overflow-hidden divide-y divide-white/5">
                  <button
                    type="button"
                    onClick={() => {
                      setActiveTab('registered_games');
                      setMobileView('content');
                    }}
                    className="w-full flex items-center justify-between p-3.5 text-left hover:bg-white/5 active:bg-white/10 transition-colors"
                  >
                    <div className="min-w-0">
                      <div className="text-sm font-semibold text-white">Jogos Registrados</div>
                      <div className="text-xs text-gray-400">Jogos detectados e customizados</div>
                    </div>
                    <ChevronRight className="w-4 h-4 text-gray-500 shrink-0" />
                  </button>

                  <button
                    type="button"
                    onClick={() => {
                      setActiveTab('activity_privacy');
                      setMobileView('content');
                    }}
                    className="w-full flex items-center justify-between p-3.5 text-left hover:bg-white/5 active:bg-white/10 transition-colors"
                  >
                    <div className="min-w-0">
                      <div className="text-sm font-semibold text-white">Privacidade de Atividade</div>
                      <div className="text-xs text-gray-400">Exibição de status e detecção de jogos</div>
                    </div>
                    <ChevronRight className="w-4 h-4 text-gray-500 shrink-0" />
                  </button>
                </div>
              </div>

              {/* Group 2: Configurações do App */}
              <div className="space-y-1.5">
                <span className="text-[11px] font-bold text-gray-400 uppercase tracking-wider px-2 block">
                  Configurações do App
                </span>
                <div className="bg-background-darker rounded-2xl border border-white/5 overflow-hidden divide-y divide-white/5">
                  <button
                    type="button"
                    onClick={() => {
                      setActiveTab('appearance');
                      setMobileView('content');
                    }}
                    className="w-full flex items-center justify-between p-3.5 text-left hover:bg-white/5 active:bg-white/10 transition-colors"
                  >
                    <div className="min-w-0">
                      <div className="text-sm font-semibold text-white">Aparência</div>
                      <div className="text-xs text-gray-400">Temas, cores, densidade, escala</div>
                    </div>
                    <ChevronRight className="w-4 h-4 text-gray-500 shrink-0" />
                  </button>

                  <button
                    type="button"
                    onClick={() => {
                      setActiveTab('accessibility');
                      setMobileView('content');
                    }}
                    className="w-full flex items-center justify-between p-3.5 text-left hover:bg-white/5 active:bg-white/10 transition-colors"
                  >
                    <div className="min-w-0">
                      <div className="text-sm font-semibold text-white">Acessibilidade</div>
                      <div className="text-xs text-gray-400">Tamanho do texto, contraste, movimento</div>
                    </div>
                    <ChevronRight className="w-4 h-4 text-gray-500 shrink-0" />
                  </button>

                  <button
                    type="button"
                    onClick={() => {
                      setActiveTab('audio');
                      setMobileView('content');
                    }}
                    className="w-full flex items-center justify-between p-3.5 text-left hover:bg-white/5 active:bg-white/10 transition-colors"
                  >
                    <div className="min-w-0">
                      <div className="text-sm font-semibold text-white">Voz & Vídeo</div>
                      <div className="text-xs text-gray-400">Microfone, autofalante, câmera, VAD</div>
                    </div>
                    <ChevronRight className="w-4 h-4 text-gray-500 shrink-0" />
                  </button>

                  <button
                    type="button"
                    onClick={() => {
                      setActiveTab('notifications');
                      setMobileView('content');
                    }}
                    className="w-full flex items-center justify-between p-3.5 text-left hover:bg-white/5 active:bg-white/10 transition-colors"
                  >
                    <div className="min-w-0">
                      <div className="text-sm font-semibold text-white">Notificações & Sons</div>
                      <div className="text-xs text-gray-400">Sons do sistema, alertas na área de trabalho</div>
                    </div>
                    <ChevronRight className="w-4 h-4 text-gray-500 shrink-0" />
                  </button>

                  <button
                    type="button"
                    onClick={() => {
                      setActiveTab('streamer_mode');
                      setMobileView('content');
                    }}
                    className="w-full flex items-center justify-between p-3.5 text-left hover:bg-white/5 active:bg-white/10 transition-colors"
                  >
                    <div className="min-w-0">
                      <div className="text-sm font-semibold text-white">Modo Streamer</div>
                      <div className="text-xs text-gray-400">Proteção de dados, censura e silêncio em transmissões</div>
                    </div>
                    <ChevronRight className="w-4 h-4 text-gray-500 shrink-0" />
                  </button>
                </div>
              </div>

              {/* Group 3: Sair da Conta */}
              <div className="pt-2">
                <div className="bg-background-darker rounded-2xl border border-white/5 overflow-hidden">
                  <button
                    type="button"
                    onClick={handleLogout}
                    className="w-full flex items-center justify-between p-3.5 text-left hover:bg-red-500/10 active:bg-red-500/20 text-red-400 transition-colors"
                  >
                    <div className="min-w-0">
                      <div className="text-sm font-semibold">Sair da Conta</div>
                      <div className="text-xs text-red-400/70">Desconectar desta sessão</div>
                    </div>
                    <ChevronRight className="w-4 h-4 text-red-400/50 shrink-0" />
                  </button>
                </div>
              </div>
            </div>
          </div>
        )}

        {/* ======================================================== */}
        {/* DESKTOP SIDEBAR (Visible on md: and above) */}
        {/* ======================================================== */}
        <div className="hidden md:flex w-60 bg-background-darkest border-r border-white/10 flex-col p-3 shrink-0 overflow-y-auto chat-scrollbar justify-between">
          <div className="flex flex-col items-stretch gap-0.5 flex-1 flex-shrink-0">
            <nav className="flex flex-col items-stretch gap-0.5 flex-1 flex-shrink-0">
              <span className="text-[11px] font-bold text-gray-400 uppercase tracking-wider px-2.5 mb-1 mt-1">
                Configurações de Usuário
              </span>

              {/* Tab: Minha Conta */}
              <button
                type="button"
                onClick={() => setActiveTab('account')}
                aria-current={activeTab === 'account' ? 'page' : undefined}
                className={`flex items-center px-2.5 py-1.5 rounded-md text-sm font-medium transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand-500 ${
                  activeTab === 'account'
                    ? 'bg-white/10 text-white font-medium'
                    : 'text-gray-400 hover:text-gray-200 hover:bg-white/5'
                }`}
              >
                <span>Minha Conta</span>
              </button>

              {/* Tab: Privacidade e Segurança */}
              <button
                type="button"
                onClick={() => setActiveTab('privacy')}
                aria-current={activeTab === 'privacy' ? 'page' : undefined}
                className={`flex items-center px-2.5 py-1.5 rounded-md text-sm font-medium transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand-500 ${
                  activeTab === 'privacy'
                    ? 'bg-white/10 text-white font-medium'
                    : 'text-gray-400 hover:text-gray-200 hover:bg-white/5'
                }`}
              >
                <span>Privacidade e Segurança</span>
              </button>

              {/* Tab: Dispositivos & Sessões */}
              <button
                type="button"
                onClick={() => setActiveTab('sessions')}
                aria-current={activeTab === 'sessions' ? 'page' : undefined}
                className={`flex items-center px-2.5 py-1.5 rounded-md text-sm font-medium transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand-500 ${
                  activeTab === 'sessions'
                    ? 'bg-white/10 text-white font-medium'
                    : 'text-gray-400 hover:text-gray-200 hover:bg-white/5'
                }`}
              >
                <span>Dispositivos & Sessões</span>
              </button>

              <div className="h-[1px] bg-white/10 my-2 mx-1" />

              <span className="text-[11px] font-bold text-gray-400 uppercase tracking-wider px-2.5 mb-1 mt-1">
                Configurações de Atividade
              </span>

              {/* Tab: Jogos Registrados */}
              <button
                type="button"
                onClick={() => setActiveTab('registered_games')}
                aria-current={activeTab === 'registered_games' ? 'page' : undefined}
                className={`flex items-center px-2.5 py-1.5 rounded-md text-sm font-medium transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand-500 ${
                  activeTab === 'registered_games'
                    ? 'bg-white/10 text-white font-medium'
                    : 'text-gray-400 hover:text-gray-200 hover:bg-white/5'
                }`}
              >
                <span>Jogos Registrados</span>
              </button>

              {/* Tab: Privacidade de Atividade */}
              <button
                type="button"
                onClick={() => setActiveTab('activity_privacy')}
                aria-current={activeTab === 'activity_privacy' ? 'page' : undefined}
                className={`flex items-center px-2.5 py-1.5 rounded-md text-sm font-medium transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand-500 ${
                  activeTab === 'activity_privacy'
                    ? 'bg-white/10 text-white font-medium'
                    : 'text-gray-400 hover:text-gray-200 hover:bg-white/5'
                }`}
              >
                <span>Privacidade de Atividade</span>
              </button>

              <div className="h-[1px] bg-white/10 my-2 mx-1" />

              <span className="text-[11px] font-bold text-gray-400 uppercase tracking-wider px-2.5 mb-1 mt-1">
                Configurações do App
              </span>

              {/* Tab: Aparência */}
              <button
                type="button"
                onClick={() => setActiveTab('appearance')}
                aria-current={activeTab === 'appearance' ? 'page' : undefined}
                className={`flex items-center px-2.5 py-1.5 rounded-md text-sm font-medium transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand-500 ${
                  activeTab === 'appearance'
                    ? 'bg-white/10 text-white font-medium'
                    : 'text-gray-400 hover:text-gray-200 hover:bg-white/5'
                }`}
              >
                <span>Aparência</span>
              </button>

              {/* Tab: Acessibilidade */}
              <button
                type="button"
                onClick={() => setActiveTab('accessibility')}
                aria-current={activeTab === 'accessibility' ? 'page' : undefined}
                className={`flex items-center px-2.5 py-1.5 rounded-md text-sm font-medium transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand-500 ${
                  activeTab === 'accessibility'
                    ? 'bg-white/10 text-white font-medium'
                    : 'text-gray-400 hover:text-gray-200 hover:bg-white/5'
                }`}
              >
                <span>Acessibilidade</span>
              </button>

              {/* Tab: Voz & Vídeo */}
              <button
                type="button"
                onClick={() => setActiveTab('audio')}
                aria-current={activeTab === 'audio' ? 'page' : undefined}
                className={`flex items-center px-2.5 py-1.5 rounded-md text-sm font-medium transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand-500 ${
                  activeTab === 'audio'
                    ? 'bg-white/10 text-white font-medium'
                    : 'text-gray-400 hover:text-gray-200 hover:bg-white/5'
                }`}
              >
                <span>Voz & Vídeo</span>
              </button>

              {/* Tab: Notificações & Sons */}
              <button
                type="button"
                onClick={() => setActiveTab('notifications')}
                aria-current={activeTab === 'notifications' ? 'page' : undefined}
                className={`flex items-center px-2.5 py-1.5 rounded-md text-sm font-medium transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand-500 ${
                  activeTab === 'notifications'
                    ? 'bg-white/10 text-white font-medium'
                    : 'text-gray-400 hover:text-gray-200 hover:bg-white/5'
                }`}
              >
                <span>Notificações & Sons</span>
              </button>

              {/* Tab: Modo Streamer */}
              <button
                type="button"
                onClick={() => setActiveTab('streamer_mode')}
                aria-current={activeTab === 'streamer_mode' ? 'page' : undefined}
                className={`flex items-center justify-between px-2.5 py-1.5 rounded-md text-sm font-medium transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand-500 ${
                  activeTab === 'streamer_mode'
                    ? 'bg-white/10 text-white font-medium'
                    : 'text-gray-400 hover:text-gray-200 hover:bg-white/5'
                }`}
              >
                <span>Modo Streamer</span>
                {useStreamerModeStore.getState().enabled && (
                  <span
                    className={`w-2 h-2 rounded-full bg-brand-500 ${
                      reducedMotion ? '' : 'animate-pulse motion-reduce:animate-none'
                    }`}
                  />
                )}
              </button>

              {/* Tab: Preferências */}
              <button
                type="button"
                onClick={() => setActiveTab('preferences')}
                aria-current={activeTab === 'preferences' ? 'page' : undefined}
                className={`flex items-center px-2.5 py-1.5 rounded-md text-sm font-medium transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand-500 ${
                  activeTab === 'preferences'
                    ? 'bg-white/10 text-white font-medium'
                    : 'text-gray-400 hover:text-gray-200 hover:bg-white/5'
                }`}
              >
                <span>Preferências</span>
              </button>

              {/* Tab: Atalhos do Teclado (Apenas Desktop) */}
              {isDesktop() && (
                <button
                  type="button"
                  onClick={() => setActiveTab('keybinds')}
                  aria-current={activeTab === 'keybinds' ? 'page' : undefined}
                  className={`flex items-center px-2.5 py-1.5 rounded-md text-sm font-medium transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand-500 ${
                    activeTab === 'keybinds'
                      ? 'bg-white/10 text-white font-medium'
                      : 'text-gray-400 hover:text-gray-200 hover:bg-white/5'
                  }`}
                >
                  <span>Atalhos do Teclado</span>
                </button>
              )}
            </nav>
          </div>

          {/* Bottom Logout */}
          <div className="pt-2 border-t border-white/10 flex flex-col gap-1 flex-shrink-0 mt-auto">
            <ModalButton
              type="error"
              size="small"
              fullWidth
              prefix={<LogOut className="w-3.5 h-3.5" />}
              onClick={handleLogout}
            >
              Sair da Conta
            </ModalButton>
          </div>
        </div>

        {/* ======================================================== */}
        {/* MAIN CONTENT AREA (Visible on desktop OR on mobile when mobileView === 'content') */}
        {/* ======================================================== */}
        <div className={`${mobileView === 'content' ? 'flex' : 'hidden md:flex'} flex-1 flex-col overflow-hidden bg-background-dark relative min-w-0 min-h-0`}>
          
          {/* Mobile Drilldown Top Bar (Back Arrow + Title + Close) */}
          <div
            style={{ paddingTop: 'max(env(safe-area-inset-top, 0px), 2.75rem)' }}
            className="flex md:hidden items-center justify-between px-4 pb-3.5 border-b border-white/10 bg-background-darkest flex-shrink-0"
          >
            <div className="flex items-center gap-2">
              <ModalButton
                type="tertiary"
                size="small"
                prefix={<ArrowLeft className="w-4 h-4" />}
                onClick={() => setMobileView('menu')}
                aria-label="Voltar"
                className="-ml-1 text-gray-300 hover:text-white"
              >
                Voltar
              </ModalButton>
            </div>
            <h2 className="text-sm font-bold text-white truncate max-w-[180px]">
              {TAB_TITLES[activeTab].mobile}
            </h2>
            <ModalButton
              type="tertiary"
              shape="circle"
              size="small"
              svgOnly
              onClick={attemptClose}
              aria-label="Fechar"
              className="text-gray-400 hover:text-white"
              title="Fechar"
            >
              <X className="w-5 h-5" />
            </ModalButton>
          </div>

          {/* Desktop Top Header */}
          <div className="hidden md:block shrink-0">
            <ChatHeader
              showSearch={false}
              title={
                <div className="flex items-center gap-3 min-w-0">
                  <h1 id="profile-modal-title" className="font-bold text-gray-100 truncate text-base">
                    {TAB_TITLES[activeTab].desktop}
                  </h1>
                </div>
              }
              actions={
                <ModalButton
                  type="tertiary"
                  shape="circle"
                  size="small"
                  svgOnly
                  onClick={attemptClose}
                  aria-label="Fechar configurações"
                  className="text-gray-400 hover:text-white"
                  title="Fechar Configurações (ESC)"
                >
                  <X className="w-5 h-5" />
                </ModalButton>
              }
            />
          </div>

          {/* Hidden File Inputs for Avatar and Banner */}
          <input
            ref={bannerFileInputRef}
            type="file"
            accept="image/*"
            onChange={handleBannerUpload}
            className="hidden"
          />
          <input
            ref={avatarFileInputRef}
            type="file"
            accept="image/*"
            onChange={handleAvatarUpload}
            className="hidden"
          />

          {/* Scrollable Tab Content Container */}
          <div className="flex-1 p-4 sm:p-8 overflow-y-auto chat-scrollbar space-y-5 min-h-0 overscroll-contain touch-pan-y">
            {/* TAB 1: MINHA CONTA (UNIFIED WITH PROFILE CUSTOMIZATION) */}
            {activeTab === 'account' && (
              <AccountTab
                user={user}
                effectiveBannerSrc={effectiveBannerSrc}
                effectiveAvatarSrc={effectiveAvatarSrc}
                customStatus={customStatus}
                bio={bio}
                onTriggerBannerUpload={() => bannerFileInputRef.current?.click()}
                onTriggerAvatarUpload={() => avatarFileInputRef.current?.click()}
                onOpenEditDisplayName={() => setActiveAccountModal('displayName')}
                onCustomStatusChange={setCustomStatus}
                onBioChange={setBio}
                onSubmitBioAndStatus={handleSaveBioAndStatus}
              />
            )}

            {/* TAB: PRIVACIDADE E SEGURANÇA */}
            {activeTab === 'privacy' && (
              <PrivacyTab onOpenAccountModal={setActiveAccountModal} />
            )}

            {/* TAB: SESSÕES ATIVAS & DISPOSITIVOS */}
            {activeTab === 'sessions' && (
              <div className="animate-in fade-in">
                <SessionsSettingsView />
              </div>
            )}

            {/* TAB: JOGOS REGISTRADOS */}
            {activeTab === 'registered_games' && (
              <div className="animate-in fade-in">
                <RegisteredGamesView />
              </div>
            )}

            {/* TAB: PRIVACIDADE DE ATIVIDADE */}
            {activeTab === 'activity_privacy' && (
              <div className="animate-in fade-in">
                <ActivityPrivacySettingsView />
              </div>
            )}

            {/* TAB: CENTRAL DE ACESSIBILIDADE */}
            {activeTab === 'accessibility' && (
              <div className="animate-in fade-in">
                <AccessibilitySettingsView />
              </div>
            )}

            {/* TAB: APARÊNCIA & TEMA */}
            {activeTab === 'appearance' && (
              <AppearanceTab />
            )}

            {/* TAB: VOZ & VÍDEO */}
            {activeTab === 'audio' && (
              <VoiceVideoTab isMobileDevice={isMobileDevice} />
            )}

            {/* TAB: NOTIFICAÇÕES & SONS */}
            {activeTab === 'notifications' && (
              <NotificationsSettingsView />
            )}

            {/* TAB: MODO STREAMER */}
            {activeTab === 'streamer_mode' && (
              <StreamerModeTab />
            )}

            {/* TAB: PREFERÊNCIAS DO SISTEMA */}
            {activeTab === 'preferences' && (
              <PreferencesSettingsView />
            )}

            {/* TAB: ATALHOS DO TECLADO (Apenas Desktop) */}
            {activeTab === 'keybinds' && isDesktop() && (
              <div className="space-y-6 flex-1 overflow-y-auto chat-scrollbar pr-1">
                <KeybindSettingsView />
              </div>
            )}
          </div>
        </div>
      </div>

      {/* --- SUBMODALS FOR ACCOUNT EDITING --- */}
      <AccountSubModals
        activeModal={activeAccountModal}
        onOpenModal={setActiveAccountModal}
        onClose={() => setActiveAccountModal(null)}
      />

      {/* Image Crop & Framing Modal */}
      <ImageCropModal
        isOpen={isCropOpen}
        file={cropFile}
        cropType={cropType}
        onConfirm={handleCropConfirmed}
        onCancel={() => setIsCropOpen(false)}
      />

      <UnsavedChangesBar
        show={hasUnsavedServerChanges}
        isShaking={isShaking}
        isSaving={isSavingBio || isUploadingAvatar || isUploadingBanner}
        error={profileSaveError}
        onSave={handleSaveServerProfile}
        onRevert={handleRevertServerProfile}
      />
    </div>
  );
};
