import React, { useState } from 'react';
import { Download, EyeOff } from 'lucide-react';
import { useAuthStore } from '../../../stores/authStore';
import { useSettingsStore } from '../../../stores/settingsStore';
import { useStreamerModeStore } from '../../../stores/streamerModeStore';
import { showAlert } from '../../../stores/confirmModalStore';
import { api } from '../../../lib/api';
import {
  MODAL_DESCRIPTION_CLASS,
  MODAL_DIVIDER_CLASS,
  MODAL_SECTION_HEADER_CLASS,
  MODAL_TOGGLE_HEADER_CLASS,
} from '../../../constants/modalTypography';
import { ModalButton } from '@/components/ui/modal-button';
import { SettingsGroup, SettingsRow } from '../../ui/settings-group';
import { SecurityView } from '../SecurityView';
import { AccountSubModalType } from './AccountSubModals';

interface PrivacyTabProps {
  onOpenAccountModal: (modal: AccountSubModalType) => void;
}

export const PrivacyTab: React.FC<PrivacyTabProps> = ({ onOpenAccountModal }) => {
  const user = useAuthStore((s) => s.user);
  const dmPrivacy = useSettingsStore((s) => s.dmPrivacy);
  const setDmPrivacy = useSettingsStore((s) => s.setDmPrivacy);
  const streamerModeActive = useStreamerModeStore((s) => s.enabled && s.hidePersonalData);

  const [revealEmail, setRevealEmail] = useState(false);
  const [revealPhone, setRevealPhone] = useState(false);
  const [isExportingData, setIsExportingData] = useState(false);

  if (!user) return null;

  const getMaskedEmail = (email?: string) => {
    if (!email) return 'Não informado';
    if (streamerModeActive) return '••••••••••••@•••••••';
    if (revealEmail) return email;
    const parts = email.split('@');
    if (parts.length !== 2) return '••••••••••••';
    const [name, domain] = parts;
    const maskedName = name.length > 2 ? name[0] + '••••••' + name.slice(-1) : '••••••';
    return `${maskedName}@${domain}`;
  };

  const getMaskedPhone = (phone?: string) => {
    if (!phone) return 'Nenhum adicionado';
    if (revealPhone) return phone;
    return `(••) •••••-••${phone.slice(-2)}`;
  };

  const handleExportData = async () => {
    setIsExportingData(true);
    try {
      const data = await api.auth.exportData();
      const blob = new Blob([JSON.stringify(data, null, 2)], { type: 'application/json' });
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = `zerovc-data-${user.username || 'user'}-${new Date().toISOString().split('T')[0]}.json`;
      document.body.appendChild(a);
      a.click();
      document.body.removeChild(a);
      URL.revokeObjectURL(url);
    } catch (err: any) {
      showAlert({ title: 'Erro', message: err.message || 'Erro ao exportar dados da conta.', variant: 'danger' });
    } finally {
      setIsExportingData(false);
    }
  };

  return (
    <div className="space-y-6 animate-in fade-in">
      {/* 1. Credenciais de Acesso (Usuário, E-mail, Telefone, Senha & 2FA) */}
      <SettingsGroup title="Credenciais de Acesso" cardClassName="divide-y-0">
        <SettingsRow
          label="Nome de Usuário"
          control={
            <div className="flex items-center gap-3 flex-wrap justify-end">
              <span className="text-xs font-semibold text-gray-200 font-mono">
                @{user.username}
              </span>
              <ModalButton
                type="secondary"
                size="small"
                aria-label="Editar nome de usuário"
                onClick={() => onOpenAccountModal('username')}
              >
                Editar
              </ModalButton>
            </div>
          }
        />

        <SettingsRow
          label="Endereço de E-mail"
          control={
            <div className="flex items-center gap-3 flex-wrap justify-end">
              <div className="flex items-center gap-2">
                <span className="text-xs text-gray-200 font-mono">
                  {getMaskedEmail(user.email)}
                </span>
                {!streamerModeActive ? (
                  <button
                    type="button"
                    onClick={() => setRevealEmail(!revealEmail)}
                    className="text-xs text-brand-400 hover:underline cursor-pointer font-medium"
                  >
                    {revealEmail ? 'Ocultar' : 'Revelar'}
                  </button>
                ) : (
                  <span className="text-[10px] text-indigo-400 font-semibold flex items-center gap-1">
                    <EyeOff className="w-2.5 h-2.5" />
                    <span>Oculto pelo Modo Streamer</span>
                  </span>
                )}
              </div>
              <ModalButton
                type="secondary"
                size="small"
                onClick={() => onOpenAccountModal('email')}
              >
                Editar
              </ModalButton>
            </div>
          }
        />

        <SettingsRow
          label="Número de Telefone"
          control={
            <div className="flex items-center gap-3 flex-wrap justify-end">
              <div className="flex items-center gap-2">
                <span className="text-xs text-gray-200 font-mono">
                  {getMaskedPhone(user.phone_number)}
                </span>
                {user.phone_number && (
                  <button
                    type="button"
                    onClick={() => setRevealPhone(!revealPhone)}
                    className="text-xs text-brand-400 hover:underline cursor-pointer font-medium"
                  >
                    {revealPhone ? 'Ocultar' : 'Revelar'}
                  </button>
                )}
              </div>
              <ModalButton
                type="secondary"
                size="small"
                aria-label={user.phone_number ? 'Editar número de telefone' : 'Adicionar número de telefone'}
                onClick={() => onOpenAccountModal('phone')}
              >
                {user.phone_number ? 'Editar' : 'Adicionar'}
              </ModalButton>
            </div>
          }
        />

        <SettingsRow
          label="Senha da Conta"
          control={
            <div className="flex items-center gap-3 flex-wrap justify-end">
              <span className="text-xs text-gray-500 font-mono tracking-widest">••••••••••••••••</span>
              <ModalButton
                type="primary"
                size="small"
                onClick={() => onOpenAccountModal('password')}
              >
                Mudar Senha
              </ModalButton>
            </div>
          }
        />

        <SettingsRow
          label="Autenticação de Dois Fatores (2FA)"
          badge={
            <span
              className={`px-2 py-0.5 rounded-full text-[10px] font-bold border ${
                user.two_factor_enabled
                  ? 'bg-emerald-500/10 text-emerald-400 border-emerald-500/20'
                  : 'bg-amber-500/10 text-amber-400 border-amber-500/20'
              }`}
            >
              {user.two_factor_enabled ? 'ATIVADO' : 'DESATIVADO'}
            </span>
          }
          description="Proteja sua conta adicionando uma etapa de confirmação via código TOTP (Google Authenticator / Authy)."
          control={
            <ModalButton
              type={user.two_factor_enabled ? 'error' : 'primary'}
              size="small"
              onClick={() => onOpenAccountModal('2fa')}
            >
              {user.two_factor_enabled ? 'Desativar 2FA' : 'Habilitar 2FA'}
            </ModalButton>
          }
        />
      </SettingsGroup>

      <div className={MODAL_DIVIDER_CLASS} />

      {/* 2. Mensagens Diretas (DMs) */}
      <div>
        <h4 className={MODAL_SECTION_HEADER_CLASS}>Mensagens Diretas (DMs)</h4>
        <div className="space-y-2.5">
          {[
            { value: 'everyone' as const, label: 'Todos os Membros' },
            { value: 'friends_only' as const, label: 'Apenas Amigos' },
          ].map((option) => {
            const selected = dmPrivacy === option.value;
            return (
              <label
                key={option.value}
                onClick={() => setDmPrivacy(option.value)}
                className="flex items-center gap-3 cursor-pointer select-none group w-fit"
              >
                <div
                  className={`w-4 h-4 rounded-full border flex items-center justify-center transition-all ${
                    selected
                      ? 'border-brand-500 bg-brand-500/10'
                      : 'border-white/25 bg-transparent group-hover:border-white/45'
                  }`}
                >
                  <div
                    className={`w-2 h-2 rounded-full bg-brand-500 transition-transform duration-150 ${
                      selected ? 'scale-100' : 'scale-0'
                    }`}
                  />
                </div>
                <span
                  className={`text-xs md:text-sm font-medium transition-colors ${
                    selected ? 'text-white' : 'text-gray-300 group-hover:text-gray-100'
                  }`}
                >
                  {option.label}
                </span>
              </label>
            );
          })}
        </div>
      </div>

      <div className={MODAL_DIVIDER_CLASS} />

      {/* 3. Criptografia de Ponta a Ponta (E2EE) */}
      <SecurityView />

      <div className={MODAL_DIVIDER_CLASS} />

      {/* 4. Gestão de Dados e Conta (LGPD / GDPR) */}
      <div>
        <h4 className={MODAL_SECTION_HEADER_CLASS}>Gestão de Dados e Conta (LGPD)</h4>
        <div className="space-y-4">
          {/* Export Data */}
          <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-3">
            <div className="space-y-0.5">
              <span className={`${MODAL_TOGGLE_HEADER_CLASS} block`}>Exportar Meus Dados (JSON)</span>
              <p className={`${MODAL_DESCRIPTION_CLASS} max-w-md`}>
                Baixe uma cópia estruturada em JSON com todas as suas informações de perfil, servidores associados e lista de contatos.
              </p>
            </div>
            <ModalButton
              type="secondary"
              size="small"
              loading={isExportingData}
              prefix={<Download className="w-3.5 h-3.5" />}
              onClick={handleExportData}
              className="self-start sm:self-auto shrink-0"
            >
              {isExportingData ? 'Exportando...' : 'Exportar Dados'}
            </ModalButton>
          </div>

          {/* Delete Account (Danger Zone) */}
          <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-3">
            <div className="space-y-0.5">
              <span className={`${MODAL_TOGGLE_HEADER_CLASS} block`}>Excluir Conta Permanentemente</span>
              <p className={`${MODAL_DESCRIPTION_CLASS} max-w-md`}>
                Esta ação é irreversível. Todos os seus dados, mensagens, servidores próprios e amizades serão permanentemente apagados.
              </p>
            </div>
            <ModalButton
              type="error"
              size="small"
              onClick={() => onOpenAccountModal('deleteAccount')}
              className="self-start sm:self-auto shrink-0"
            >
              Excluir Conta
            </ModalButton>
          </div>
        </div>
      </div>
    </div>
  );
};
