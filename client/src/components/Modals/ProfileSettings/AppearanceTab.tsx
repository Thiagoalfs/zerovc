import React, { useMemo } from 'react';
import { Bot, Check, Palette } from 'lucide-react';
import { Slider } from '@/components/ui/slider';
import { SquishSwitch } from '../../ui/squish-switch';
import { SettingsGroup, SettingsRow } from '../../ui/settings-group';
import { UserAvatar } from '../../Common/UserAvatar';
import { useAuthStore } from '../../../stores/authStore';
import {
  useSettingsStore,
  ThemeMode,
  AccentColor,
} from '../../../stores/settingsStore';
import {
  MODAL_DIVIDER_CLASS,
  MODAL_SECTION_HEADER_CLASS,
} from '../../../constants/modalTypography';

const FONT_SIZE_STEPS = [
  { value: 12, label: '12px (Compacto)' },
  { value: 14, label: '14px (Padrão)' },
  { value: 18, label: '18px (Grande)' },
  { value: 22, label: '22px (Extra Grande)' },
];

const ACCENT_COLOR_PREVIEWS: Record<
  AccentColor,
  { hex: string; bgSoft: string; border: string; text: string; label: string }
> = {
  indigo: { hex: '#5865F2', bgSoft: 'rgba(88, 101, 242, 0.15)', border: 'rgba(88, 101, 242, 0.35)', text: '#818cf8', label: 'Índigo' },
  purple: { hex: '#8b5cf6', bgSoft: 'rgba(139, 92, 246, 0.15)', border: 'rgba(139, 92, 246, 0.35)', text: '#c084fc', label: 'Roxo Elétrico' },
  emerald: { hex: '#10b981', bgSoft: 'rgba(16, 185, 129, 0.15)', border: 'rgba(16, 185, 129, 0.35)', text: '#34d399', label: 'Esmeralda' },
  rose: { hex: '#ec4899', bgSoft: 'rgba(236, 72, 153, 0.15)', border: 'rgba(236, 72, 153, 0.35)', text: '#f472b6', label: 'Rosa Fúcsia' },
  cyan: { hex: '#06b6d4', bgSoft: 'rgba(6, 182, 212, 0.15)', border: 'rgba(6, 182, 212, 0.35)', text: '#22d3ee', label: 'Ciano Aqua' },
  amber: { hex: '#f59e0b', bgSoft: 'rgba(245, 158, 11, 0.15)', border: 'rgba(245, 158, 11, 0.35)', text: '#fbbf24', label: 'Âmbar Solar' },
};

export const AppearanceTab: React.FC = () => {
  const user = useAuthStore((s) => s.user);
  const {
    theme,
    accentColor,
    chatDensity,
    uiZoom,
    autoplayGifs,
    chatFontSize,
    setTheme,
    setAccentColor,
    setChatDensity,
    setUiZoom,
    setAutoplayGifs,
    setChatFontSize,
  } = useSettingsStore();

  const currentFontSizeIndex = useMemo(() => {
    const exactIndex = FONT_SIZE_STEPS.findIndex((s) => s.value === chatFontSize);
    if (exactIndex !== -1) return exactIndex;
    let closestIdx = 1;
    let minDiff = Infinity;
    FONT_SIZE_STEPS.forEach((step, idx) => {
      const diff = Math.abs(step.value - chatFontSize);
      if (diff < minDiff) {
        minDiff = diff;
        closestIdx = idx;
      }
    });
    return closestIdx;
  }, [chatFontSize]);

  const activeAccent = ACCENT_COLOR_PREVIEWS[accentColor] || ACCENT_COLOR_PREVIEWS.indigo;
  const isCompact = chatDensity === 'compact';
  const isLight = theme === 'light';
  const isOled = theme === 'oled';

  return (
    <div className="space-y-6 animate-in fade-in">
      {/* Live Interactive Appearance Preview */}
      <div>
        <div className="flex items-center justify-between mb-3">
          <h4 className={`${MODAL_SECTION_HEADER_CLASS} flex items-center gap-1.5 !mb-0`}>
            <Palette className="w-3.5 h-3.5 text-brand-400" />
            Prévia de Aparência
          </h4>
          <span className="text-[11px] text-gray-500">Atualização em tempo real</span>
        </div>

        {/* Simulated App / Chat Box */}
        <div
          className={`border transition-all duration-200 overflow-hidden relative ${
            isLight
              ? 'bg-[#ffffff] border-black/10 text-gray-800'
              : isOled
              ? 'bg-[#000000] border-white/15 text-gray-100'
              : 'bg-[#313338] border-white/10 text-gray-100'
          }`}
        >
          {/* Simulated Messages Area */}
          <div className="p-3 sm:p-4 space-y-3">
            {/* Message 1: ZeroVC Bot */}
            {isCompact ? (
              <div
                className="flex items-baseline gap-2 leading-relaxed"
                style={{ fontSize: `${chatFontSize}px` }}
              >
                <span
                  className="font-mono text-gray-500 select-none w-10 shrink-0 text-right"
                  style={{ fontSize: `${Math.max(10, chatFontSize - 2)}px` }}
                >
                  11:42
                </span>
                <div className="flex-1 min-w-0">
                  <span
                    className="font-semibold mr-1.5 cursor-pointer hover:underline inline-flex items-center gap-1"
                    style={{ color: activeAccent.text }}
                  >
                    ZeroVC Bot:
                  </span>
                  <span className={isLight ? 'text-gray-800' : 'text-gray-200'}>
                    Bem-vindo ao servidor! Experimente personalizar suas cores e temas no perfil{' '}
                  </span>
                  <span
                    className="px-1.5 py-0.2 rounded font-semibold inline-flex items-center gap-0.5"
                    style={{
                      backgroundColor: activeAccent.bgSoft,
                      color: activeAccent.text,
                      border: `1px solid ${activeAccent.border}`,
                      fontSize: `${Math.max(10, chatFontSize - 2)}px`,
                    }}
                  >
                    @{user?.display_name || user?.username || 'Você'}
                  </span>
                </div>
              </div>
            ) : (
              <div className="flex gap-3 items-start">
                <div
                  className="w-9 h-9 rounded-full flex items-center justify-center text-white shadow-sm flex-shrink-0"
                  style={{ backgroundColor: activeAccent.hex }}
                >
                  <Bot className="w-5 h-5" />
                </div>
                <div className="flex-1 min-w-0">
                  <div className="flex items-baseline gap-2 mb-0.5">
                    <span
                      className="font-bold hover:underline cursor-pointer"
                      style={{ color: activeAccent.text, fontSize: `${Math.max(12, chatFontSize)}px` }}
                    >
                      ZeroVC Bot
                    </span>
                    <span
                      className="px-1 py-0.2 text-[9px] font-extrabold uppercase rounded text-white"
                      style={{ backgroundColor: activeAccent.hex }}
                    >
                      BOT
                    </span>
                    <span className="text-[10px] text-gray-400">Hoje às 11:42</span>
                  </div>
                  <div
                    className={`leading-relaxed ${isLight ? 'text-gray-700' : 'text-gray-300'}`}
                    style={{ fontSize: `${chatFontSize}px` }}
                  >
                    Bem-vindo ao servidor! Experimente personalizar suas cores e temas no perfil{' '}
                    <span
                      className="px-1.5 py-0.5 rounded font-semibold inline-flex items-center gap-0.5"
                      style={{
                        backgroundColor: activeAccent.bgSoft,
                        color: activeAccent.text,
                        border: `1px solid ${activeAccent.border}`,
                        fontSize: `${Math.max(11, chatFontSize - 1)}px`,
                      }}
                    >
                      @{user?.display_name || user?.username || 'Você'}
                    </span>
                  </div>
                </div>
              </div>
            )}

            {/* Message 2: Current User */}
            {isCompact ? (
              <div>
                <div
                  className="flex items-baseline gap-2 leading-relaxed"
                  style={{ fontSize: `${chatFontSize}px` }}
                >
                  <span
                    className="font-mono text-gray-500 select-none w-10 shrink-0 text-right"
                    style={{ fontSize: `${Math.max(10, chatFontSize - 2)}px` }}
                  >
                    11:43
                  </span>
                  <div className="flex-1 min-w-0">
                    <span className={`font-semibold mr-1.5 cursor-pointer hover:underline ${isLight ? 'text-gray-900' : 'text-gray-100'}`}>
                      {user?.display_name || user?.username || 'Você'}:
                    </span>
                    <span className={isLight ? 'text-gray-800' : 'text-gray-200'}>
                      Ficou sensacional! O visual responde instantaneamente em tempo real. 🚀
                    </span>
                  </div>
                </div>
                <div className="ml-12 mt-1">
                  <span
                    className="inline-flex items-center gap-1 px-2 py-0.5 rounded-lg border cursor-pointer select-none font-semibold transition-transform active:scale-95"
                    style={{
                      backgroundColor: activeAccent.bgSoft,
                      borderColor: activeAccent.border,
                      color: activeAccent.text,
                      fontSize: `${Math.max(10, chatFontSize - 2)}px`,
                    }}
                  >
                    <span>🚀</span>
                    <span>3</span>
                  </span>
                </div>
              </div>
            ) : (
              <div className="flex gap-3 items-start">
                <UserAvatar user={user} size="md" className="flex-shrink-0" />
                <div className="flex-1 min-w-0">
                  <div className="flex items-baseline gap-2 mb-0.5">
                    <span
                      className={`font-bold hover:underline cursor-pointer ${isLight ? 'text-gray-900' : 'text-gray-100'}`}
                      style={{ fontSize: `${Math.max(12, chatFontSize)}px` }}
                    >
                      {user?.display_name || user?.username || 'Você'}
                    </span>
                    <span className="text-[10px] text-gray-400">Hoje às 11:43</span>
                  </div>
                  <div
                    className={`leading-relaxed ${isLight ? 'text-gray-700' : 'text-gray-300'}`}
                    style={{ fontSize: `${chatFontSize}px` }}
                  >
                    Ficou sensacional! O visual responde instantaneamente em tempo real. 🚀
                  </div>
                  <div className="flex items-center gap-1 mt-1.5">
                    <span
                      className="inline-flex items-center gap-1.5 px-2 py-0.5 rounded-lg border cursor-pointer select-none font-semibold transition-transform active:scale-95"
                      style={{
                        backgroundColor: activeAccent.bgSoft,
                        borderColor: activeAccent.border,
                        color: activeAccent.text,
                        fontSize: `${Math.max(10, chatFontSize - 2)}px`,
                      }}
                    >
                      <span>🚀</span>
                      <span>3</span>
                    </span>
                  </div>
                </div>
              </div>
            )}
          </div>
        </div>
      </div>

      <div className={MODAL_DIVIDER_CLASS} />

      {/* Theme Selector */}
      <div>
        <h4 className={MODAL_SECTION_HEADER_CLASS}>Tema da Interface</h4>
        <div className="flex flex-wrap gap-3 items-center">
          {[
            { id: 'dark', name: 'Escuro Padrão', color: '#313338', isLight: false },
            { id: 'oled', name: 'Preto OLED', color: '#000000', isLight: false },
            { id: 'light', name: 'Claro Diurno', color: '#ffffff', isLight: true },
          ].map((item) => {
            const isSelected = theme === item.id;
            return (
              <button
                key={item.id}
                type="button"
                onClick={() => setTheme(item.id as ThemeMode)}
                aria-label={item.name}
                className={`w-10 h-10 sm:w-11 sm:h-11 rounded-xl transition-all cursor-pointer flex items-center justify-center relative shadow-md hover:scale-105 active:scale-95 ${
                  isSelected
                    ? 'ring-2 ring-white ring-offset-2 ring-offset-background-darkest scale-105'
                    : 'opacity-85 hover:opacity-100 border border-white/10 hover:border-white/30'
                }`}
                style={{ backgroundColor: item.color }}
              >
                {isSelected && (
                  <Check
                    className={`w-5 h-5 stroke-[3] drop-shadow-sm ${
                      item.isLight ? 'text-gray-900' : 'text-white'
                    }`}
                  />
                )}
              </button>
            );
          })}
        </div>
      </div>

      <div className={MODAL_DIVIDER_CLASS} />

      {/* Accent Color */}
      <div>
        <h4 className={MODAL_SECTION_HEADER_CLASS}>Cor de Destaque</h4>
        <div className="flex flex-wrap gap-3 items-center">
          {[
            { id: 'indigo', name: 'Índigo', color: '#5865F2' },
            { id: 'purple', name: 'Roxo Elétrico', color: '#8b5cf6' },
            { id: 'emerald', name: 'Esmeralda', color: '#10b981' },
            { id: 'rose', name: 'Rosa Fúcsia', color: '#ec4899' },
            { id: 'cyan', name: 'Ciano Aqua', color: '#06b6d4' },
            { id: 'amber', name: 'Âmbar Solar', color: '#f59e0b' },
          ].map((item) => {
            const isSelected = accentColor === item.id;
            return (
              <button
                key={item.id}
                type="button"
                onClick={() => setAccentColor(item.id as AccentColor)}
                aria-label={item.name}
                className={`w-10 h-10 sm:w-11 sm:h-11 rounded-xl transition-all cursor-pointer flex items-center justify-center relative shadow-md hover:scale-105 active:scale-95 ${
                  isSelected
                    ? 'ring-2 ring-white ring-offset-2 ring-offset-background-darkest scale-105'
                    : 'opacity-85 hover:opacity-100 border border-white/10 hover:border-white/30'
                }`}
                style={{ backgroundColor: item.color }}
              >
                {isSelected && <Check className="w-5 h-5 text-white drop-shadow-sm stroke-[3]" />}
              </button>
            );
          })}
        </div>
      </div>

      <div className={MODAL_DIVIDER_CLASS} />

      {/* Chat Density */}
      <div>
        <h4 className={MODAL_SECTION_HEADER_CLASS}>Densidade de Exibição do Chat</h4>
        <div className="space-y-2.5">
          {[
            { value: 'cozy' as const, label: 'Confortável' },
            { value: 'compact' as const, label: 'Compacto' },
          ].map((option) => {
            const selected = chatDensity === option.value;
            return (
              <label
                key={option.value}
                onClick={() => setChatDensity(option.value)}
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

      {/* Font Size Scaling */}
      <div>
        <div className="flex items-center justify-between mb-3">
          <h4 className={MODAL_SECTION_HEADER_CLASS}>Tamanho da Fonte das Mensagens</h4>
          <span className="text-xs font-bold text-brand-400 bg-brand-500/10 px-2.5 py-1 rounded-xl border border-brand-500/20 font-mono">
            {chatFontSize}px
          </span>
        </div>

        <div className="space-y-2">
          <Slider
            min={0}
            max={FONT_SIZE_STEPS.length - 1}
            step={1}
            value={[currentFontSizeIndex]}
            onValueChange={([idx]) => setChatFontSize(FONT_SIZE_STEPS[idx].value)}
          />
          <div className="flex justify-between text-[10px] font-medium px-1 select-none">
            {FONT_SIZE_STEPS.map((step, idx) => {
              const isActive = idx === currentFontSizeIndex;
              return (
                <button
                  key={step.value}
                  type="button"
                  onClick={() => setChatFontSize(step.value)}
                  className={`transition-colors cursor-pointer ${
                    isActive ? 'text-brand-400 font-bold' : 'text-gray-500 hover:text-gray-300'
                  } ${idx === FONT_SIZE_STEPS.length - 1 ? 'text-right' : idx > 0 ? 'text-center' : 'text-left'}`}
                >
                  {step.label}
                </button>
              );
            })}
          </div>
        </div>
      </div>

      <div className={MODAL_DIVIDER_CLASS} />

      {/* UI Scale / Zoom */}
      <div>
        <h4 className={MODAL_SECTION_HEADER_CLASS}>Escala da Interface (Zoom)</h4>
        <div className="space-y-3">
          <div className="flex items-center justify-between">
            <span className="text-xs font-semibold text-white">Nível de Zoom</span>
            <span className="text-xs font-bold font-mono text-brand-400">{uiZoom}%</span>
          </div>

          <Slider
            min={85}
            max={125}
            step={5}
            value={[uiZoom]}
            onValueChange={([val]) => setUiZoom(val)}
          />

          <div className="flex items-center justify-between pt-1">
            <div className="flex gap-1.5">
              {[90, 100, 110, 125].map((z) => (
                <button
                  key={z}
                  type="button"
                  onClick={() => setUiZoom(z)}
                  className={`px-2.5 py-1 rounded-lg text-[11px] font-mono font-semibold transition-all cursor-pointer ${
                    uiZoom === z ? 'bg-brand-500 text-white' : 'bg-white/5 text-gray-400 hover:text-white'
                  }`}
                >
                  {z}%
                </button>
              ))}
            </div>
            <button
              type="button"
              onClick={() => setUiZoom(100)}
              className="text-[11px] text-gray-400 hover:text-white hover:underline cursor-pointer"
            >
              Restaurar Padrão
            </button>
          </div>
        </div>
      </div>

      <div className={MODAL_DIVIDER_CLASS} />

      {/* Media and GIFs */}
      <SettingsGroup title="Mídia & Animações">
        <SettingsRow
          label="Reproduzir GIFs automaticamente"
          description="Se desativado, GIFs só serão reproduzidos ao passar o cursor do mouse por cima."
          control={
            <SquishSwitch
              aria-label="Reproduzir GIFs automaticamente"
              checked={autoplayGifs}
              onCheckedChange={setAutoplayGifs}
            />
          }
        />
      </SettingsGroup>
    </div>
  );
};
