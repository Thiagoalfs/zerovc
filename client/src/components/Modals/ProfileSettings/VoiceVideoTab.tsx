import React, { useEffect, useRef, useState } from 'react';
import { Headphones, Mic, Radio, Video, VideoOff } from 'lucide-react';
import { Slider } from '@/components/ui/slider';
import { ModalButton } from '@/components/ui/modal-button';
import { SquishSwitch } from '../../ui/squish-switch';
import { SettingsGroup, SettingsRow } from '../../ui/settings-group';
import { InlineAlert } from '../../ui/inline-alert';
import { DropdownSelect } from '../../Common/DropdownSelect';
import { useSettingsStore } from '../../../stores/settingsStore';
import { audioProcessor } from '../../../lib/audioProcessor';
import { setMobileMicTesting } from '../../../lib/audioRouting';
import { livekit } from '../../../lib/livekit';
import { isTauri } from '../../../lib/platform';
import { rustMediaAdapter } from '../../../lib/rustMediaAdapter';
import {
  MODAL_DESCRIPTION_CLASS,
  MODAL_DIVIDER_CLASS,
  MODAL_FIELD_LABEL_CLASS,
  MODAL_TOGGLE_HEADER_CLASS,
} from '../../../constants/modalTypography';

interface VoiceVideoTabProps {
  isMobileDevice: boolean;
}

export const VoiceVideoTab: React.FC<VoiceVideoTabProps> = ({ isMobileDevice }) => {
  const {
    audioProcessingMode,
    rnnoiseLevel,
    vadAutoSensitivity,
    vadSensitivity,
    vadHangover,
    echoCancellation,
    noiseSuppression,
    autoGainControl,
    inputMode,
    inputVolume,
    outputVolume,
    showVoiceUsersInBar,
    setAudioProcessingMode,
    setVadAutoSensitivity,
    setVadSensitivity,
    setEchoCancellation,
    setAutoGainControl,
    setInputMode,
    setInputVolume,
    setOutputVolume,
    setShowVoiceUsersInBar,
    setAudioInputDevice,
    setAudioOutputDevice,
  } = useSettingsStore();

  const [audioInputs, setAudioInputs] = useState<MediaDeviceInfo[]>([]);
  const [audioOutputs, setAudioOutputs] = useState<MediaDeviceInfo[]>([]);
  const [selectedInput, setSelectedInput] = useState<string>(() => {
    try {
      return localStorage.getItem('zerovc_audio_input_device') || '';
    } catch {
      return '';
    }
  });
  const [selectedOutput, setSelectedOutput] = useState<string>(() => {
    try {
      return localStorage.getItem('zerovc_audio_output_device') || '';
    } catch {
      return '';
    }
  });
  const [isTestingMic, setIsTestingMic] = useState(false);
  const [micLevel, setMicLevel] = useState(0);
  const [vadLiveState, setVadLiveState] = useState({
    isSpeaking: false,
    volume: 0,
    speechProbability: 0,
    gateOpen: false,
  });

  const micStreamRef = useRef<MediaStream | null>(null);
  const micPlaybackAudioRef = useRef<HTMLAudioElement | null>(null);
  const animFrameRef = useRef<number | null>(null);
  const liveGainNodeRef = useRef<GainNode | null>(null);

  const [videoDevices, setVideoDevices] = useState<MediaDeviceInfo[]>([]);
  const [selectedVideoDevice, setSelectedVideoDevice] = useState<string>(() => {
    try {
      return localStorage.getItem('zerovc_video_device') || '';
    } catch {
      return '';
    }
  });
  const [isTestingCamera, setIsTestingCamera] = useState(false);
  const cameraVideoRef = useRef<HTMLVideoElement | null>(null);
  const cameraStreamRef = useRef<MediaStream | null>(null);

  const stopMicTest = () => {
    if (animFrameRef.current) cancelAnimationFrame(animFrameRef.current);
    if (micPlaybackAudioRef.current) {
      micPlaybackAudioRef.current.pause();
      micPlaybackAudioRef.current.srcObject = null;
      micPlaybackAudioRef.current = null;
    }
    if (micStreamRef.current) {
      micStreamRef.current.getTracks().forEach((t) => t.stop());
      micStreamRef.current = null;
    }
    audioProcessor.setVadCallback(null);
    audioProcessor.cleanup();
    setIsTestingMic(false);
    setMobileMicTesting(false);
    setMicLevel(0);
    setVadLiveState({ isSpeaking: false, volume: 0, speechProbability: 0, gateOpen: false });
  };

  const stopCameraTest = () => {
    setIsTestingCamera(false);
    if (cameraStreamRef.current) {
      cameraStreamRef.current.getTracks().forEach((t) => t.stop());
      cameraStreamRef.current = null;
    }
    if (cameraVideoRef.current) {
      cameraVideoRef.current.srcObject = null;
    }
  };

  const loadMediaDevices = async () => {
    if (!navigator.mediaDevices?.enumerateDevices) return;
    try {
      let devices = await navigator.mediaDevices.enumerateDevices();
      const hasLabels = devices.some(
        (d) => (d.kind === 'audioinput' || d.kind === 'videoinput') && d.label !== ''
      );

      if (!hasLabels && navigator.mediaDevices.getUserMedia) {
        try {
          const stream = await navigator.mediaDevices.getUserMedia({ audio: true }).catch(async () => null);
          if (stream) {
            stream.getTracks().forEach((t) => t.stop());
            devices = await navigator.mediaDevices.enumerateDevices();
          }
        } catch {}
      }

      const inputs = devices.filter((d) => d.kind === 'audioinput');
      const outputs = devices.filter((d) => d.kind === 'audiooutput');
      let videos = devices.filter((d) => d.kind === 'videoinput');

      if (isTauri() && videos.some((v) => !v.label)) {
        try {
          const nativeDevices = await rustMediaAdapter.listDevices();
          const nativeVideos = nativeDevices.filter((d) => d.kind === 'videoinput');
          if (nativeVideos.length > 0) {
            if (videos.length === 0) {
              videos = nativeVideos.map((nv) => ({
                deviceId: nv.deviceId,
                groupId: '',
                kind: 'videoinput',
                label: nv.label,
                toJSON: () => nv,
              })) as MediaDeviceInfo[];
            } else {
              videos = videos.map((v, idx) =>
                v.label || !nativeVideos[idx]?.label
                  ? v
                  : ({
                      deviceId: v.deviceId,
                      groupId: v.groupId,
                      kind: v.kind,
                      label: nativeVideos[idx].label,
                      toJSON: () => v.toJSON(),
                    } as MediaDeviceInfo)
              );
            }
          }
        } catch {}
      }

      setAudioInputs(inputs);
      setAudioOutputs(outputs);
      setVideoDevices(videos);

      const savedInput = localStorage.getItem('zerovc_audio_input_device');
      if (savedInput && inputs.some((d) => d.deviceId === savedInput)) {
        setSelectedInput(savedInput);
      } else if (inputs.length > 0 && !selectedInput) {
        setSelectedInput(inputs[0].deviceId);
      }

      const savedOutput = localStorage.getItem('zerovc_audio_output_device');
      if (savedOutput && outputs.some((d) => d.deviceId === savedOutput)) {
        setSelectedOutput(savedOutput);
      } else if (outputs.length > 0 && !selectedOutput) {
        setSelectedOutput(outputs[0].deviceId);
      }

      const savedVideo = localStorage.getItem('zerovc_video_device');
      if (savedVideo && videos.some((d) => d.deviceId === savedVideo)) {
        setSelectedVideoDevice(savedVideo);
      } else if (videos.length > 0 && !selectedVideoDevice) {
        setSelectedVideoDevice(videos[0].deviceId);
      }
    } catch (err) {
      console.warn('[VoiceVideoTab] Error enumerating media devices:', err);
    }
  };

  useEffect(() => {
    loadMediaDevices();
    navigator.mediaDevices?.addEventListener?.('devicechange', loadMediaDevices);

    const handleInputChanged = (e: any) => {
      if (e.detail?.deviceId !== undefined) setSelectedInput(e.detail.deviceId);
    };
    const handleOutputChanged = (e: any) => {
      if (e.detail?.deviceId !== undefined) setSelectedOutput(e.detail.deviceId);
    };
    window.addEventListener('zerovc:audio-input-device-changed', handleInputChanged);
    window.addEventListener('zerovc:audio-output-device-changed', handleOutputChanged);

    return () => {
      navigator.mediaDevices?.removeEventListener?.('devicechange', loadMediaDevices);
      window.removeEventListener('zerovc:audio-input-device-changed', handleInputChanged);
      window.removeEventListener('zerovc:audio-output-device-changed', handleOutputChanged);
      stopMicTest();
      stopCameraTest();
    };
  }, []);

  useEffect(() => {
    if (liveGainNodeRef.current) {
      liveGainNodeRef.current.gain.value = (inputVolume ?? 100) / 100;
    }
  }, [inputVolume]);

  // Live mic volume monitoring for input sensitivity preview (uses real AudioProcessor without playback)
  useEffect(() => {
    if (isTestingMic) return;

    let localStream: MediaStream | null = null;
    let isMounted = true;

    const startLiveMonitor = async () => {
      try {
        const stream = await navigator.mediaDevices.getUserMedia({
          audio: {
            deviceId: selectedInput ? { exact: selectedInput } : undefined,
            echoCancellation,
            autoGainControl,
            noiseSuppression: audioProcessingMode === 'webrtc' ? noiseSuppression : false,
          },
        });
        if (!isMounted) {
          stream.getTracks().forEach((t) => t.stop());
          return;
        }
        localStream = stream;

        audioProcessor.setVadCallback((data) => {
          if (!isMounted) return;
          setMicLevel(Math.round(data.volume));
          setVadLiveState(data);
        });

        const track = stream.getAudioTracks()[0];
        if (track) {
          await audioProcessor.processMicrophoneTrack(track, {
            mode: audioProcessingMode,
            rnnoiseLevel,
            vadAutoSensitivity,
            vadSensitivity,
            vadHangover,
            echoCancellation,
            noiseSuppression,
            autoGainControl,
            volume: inputVolume,
          });
        }
      } catch {
        // Microphone permission or device busy
      }
    };

    startLiveMonitor();

    return () => {
      isMounted = false;
      audioProcessor.setVadCallback(null);
      audioProcessor.cleanup();
      if (localStream) localStream.getTracks().forEach((t) => t.stop());
      setMicLevel(0);
      setVadLiveState({ isSpeaking: false, volume: 0, speechProbability: 0, gateOpen: false });
    };
  }, [isTestingMic, selectedInput]);

  const startMicTest = async () => {
    try {
      setIsTestingMic(true);
      setMobileMicTesting(true);
      const stream = await navigator.mediaDevices.getUserMedia({
        audio: {
          deviceId: selectedInput ? { exact: selectedInput } : undefined,
          echoCancellation,
          autoGainControl,
          noiseSuppression: audioProcessingMode === 'webrtc' ? noiseSuppression : false,
        },
      });
      micStreamRef.current = stream;

      audioProcessor.setVadCallback((data) => {
        setMicLevel(data.volume);
        setVadLiveState(data);
      });

      const track = stream.getAudioTracks()[0];
      if (track) {
        const processedTrack = await audioProcessor.processMicrophoneTrack(track, {
          mode: audioProcessingMode,
          rnnoiseLevel,
          vadAutoSensitivity,
          vadSensitivity,
          vadHangover,
          echoCancellation,
          noiseSuppression,
          autoGainControl,
          volume: inputVolume,
        });

        const audioEl = new Audio();
        audioEl.srcObject = new MediaStream([processedTrack]);
        audioEl.volume = Math.max(0, Math.min(1, outputVolume / 100));
        if (selectedOutput && typeof (audioEl as any).setSinkId === 'function') {
          await (audioEl as any).setSinkId(selectedOutput).catch(() => {});
        }
        await audioEl.play().catch(() => {});
        micPlaybackAudioRef.current = audioEl;
      }
    } catch (err) {
      console.error('Failed to start mic test:', err);
      setIsTestingMic(false);
      setMobileMicTesting(false);
    }
  };

  const startCameraTest = async () => {
    try {
      setIsTestingCamera(true);
      let stream: MediaStream;
      try {
        stream = await navigator.mediaDevices.getUserMedia({
          video: selectedVideoDevice ? { deviceId: { exact: selectedVideoDevice } } : true,
        });
      } catch {
        stream = await navigator.mediaDevices.getUserMedia({ video: true });
      }
      cameraStreamRef.current = stream;
      if (cameraVideoRef.current) {
        cameraVideoRef.current.srcObject = stream;
        void cameraVideoRef.current.play().catch(() => {});
      }
      try {
        const refreshed = await navigator.mediaDevices.enumerateDevices();
        const videos = refreshed.filter((d) => d.kind === 'videoinput');
        if (videos.some((v) => v.label)) {
          setVideoDevices(videos);
        }
      } catch {}
    } catch (err) {
      console.error('Failed to start camera test:', err);
      setIsTestingCamera(false);
    }
  };

  const handleDeviceChange = async (type: 'input' | 'output' | 'video', deviceId: string) => {
    if (type === 'input') {
      setSelectedInput(deviceId);
      await setAudioInputDevice(deviceId);
      if (isTestingMic) {
        stopMicTest();
        setTimeout(startMicTest, 100);
      }
    } else if (type === 'output') {
      setSelectedOutput(deviceId);
      await setAudioOutputDevice(deviceId);
    } else if (type === 'video') {
      setSelectedVideoDevice(deviceId);
      try {
        localStorage.setItem('zerovc_video_device', deviceId);
      } catch {}
      await livekit.setVideoInputDevice(deviceId);
      if (isTestingCamera) {
        stopCameraTest();
        setTimeout(startCameraTest, 100);
      }
    }
  };

  const handleInputModeChange = (mode: 'activity' | 'ptt') => {
    setInputMode(mode);
    try {
      localStorage.setItem('zerovc_input_mode', mode);
    } catch {}
  };

  return (
    <div className="space-y-6 animate-in fade-in">
      {/* Audio Devices */}
      {!isMobileDevice ? (
        <div className="space-y-4">
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-4 sm:gap-6">
            <div className="space-y-2">
              <label className={MODAL_FIELD_LABEL_CLASS}>Dispositivo de Entrada</label>
              <DropdownSelect
                prefixIcon={<Mic className="w-4 h-4" />}
                value={selectedInput}
                onChange={(val) => handleDeviceChange('input', val)}
                options={
                  audioInputs.length > 0
                    ? audioInputs.map((d) => ({
                        value: d.deviceId,
                        label: d.label || `Microfone (${d.deviceId.slice(0, 6)})`,
                      }))
                    : [{ value: '', label: 'Microfone Padrão do Sistema' }]
                }
                placeholder="Microfone Padrão do Sistema"
              />
            </div>

            <div className="space-y-2">
              <label className={MODAL_FIELD_LABEL_CLASS}>Dispositivo de Saída</label>
              <DropdownSelect
                prefixIcon={<Headphones className="w-4 h-4" />}
                value={selectedOutput}
                onChange={(val) => handleDeviceChange('output', val)}
                options={
                  audioOutputs.length > 0
                    ? audioOutputs.map((d) => ({
                        value: d.deviceId,
                        label: d.label || `Alto-falante (${d.deviceId.slice(0, 6)})`,
                      }))
                    : [{ value: '', label: 'Saída Padrão do Sistema' }]
                }
                placeholder="Saída Padrão do Sistema"
              />
            </div>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-2 gap-4 sm:gap-6">
            <div className="space-y-1.5">
              <div className="flex items-center justify-between text-xs">
                <span className={`${MODAL_FIELD_LABEL_CLASS} !mb-0`}>Volume de Entrada</span>
                <span className="font-mono font-bold text-brand-400">{inputVolume}%</span>
              </div>
              <Slider
                min={0}
                max={100}
                step={1}
                value={[inputVolume]}
                onValueChange={([val]) => setInputVolume(val)}
              />
            </div>

            <div className="space-y-1.5">
              <div className="flex items-center justify-between text-xs">
                <span className={`${MODAL_FIELD_LABEL_CLASS} !mb-0`}>Volume de Saída</span>
                <span className="font-mono font-bold text-brand-400">{outputVolume}%</span>
              </div>
              <Slider
                min={0}
                max={100}
                step={1}
                value={[outputVolume]}
                onValueChange={([val]) => setOutputVolume(val)}
              />
            </div>
          </div>
        </div>
      ) : (
        <InlineAlert variant="info" icon={<Headphones className="w-4 h-4" />}>
          <div>
            <span className="font-bold block mb-0.5">Roteamento Automático de Áudio</span>
            <span>
              No celular, o áudio e microfone são gerenciados automaticamente pelo sistema ao conectar ou desconectar fones Bluetooth e com fio.
            </span>
          </div>
        </InlineAlert>
      )}

      {/* Mic Test Section */}
      <div className="space-y-2 pt-1">
        <div>
          <span className={MODAL_FIELD_LABEL_CLASS}>Teste de Microfone</span>
          <span className={`${MODAL_DESCRIPTION_CLASS} block`}>
            Está tendo problemas? Faça um teste para verificar seu microfone.
          </span>
        </div>
        <div className="flex items-center gap-3 pt-0.5">
          <ModalButton
            type={isTestingMic ? 'error' : 'primary'}
            size="small"
            onClick={isTestingMic ? stopMicTest : startMicTest}
            className="shrink-0"
          >
            {isTestingMic ? 'Parar Teste' : 'Testar Mic'}
          </ModalButton>
          <div className="flex-1 flex items-center gap-[3px] h-8 px-3 bg-background-darkest rounded-xl border border-white/5 overflow-hidden">
            {Array.from({ length: 48 }).map((_, i) => {
              const threshold = (i / 48) * 100;
              const isActive = isTestingMic && micLevel >= threshold;
              return (
                <div
                  key={i}
                  className={`flex-1 h-3.5 rounded-full transition-colors duration-75 ${
                    isActive
                      ? 'bg-emerald-500 shadow-[0_0_6px_rgba(16,185,129,0.4)]'
                      : 'bg-white/10'
                  }`}
                />
              );
            })}
          </div>
        </div>
      </div>

      {/* Input Sensitivity Section */}
      <div className="space-y-3 pt-2">
        <div className="flex items-center justify-between">
          <div className="space-y-0.5 pr-4">
            <span className={`${MODAL_TOGGLE_HEADER_CLASS} block`}>
              Determinar sensibilidade de entrada automaticamente
            </span>
            <p className={MODAL_DESCRIPTION_CLASS}>
              Controla a quantidade de som que o ZeroVC transmite do seu microfone.
            </p>
          </div>
          <SquishSwitch
            aria-label="Determinar sensibilidade de entrada automaticamente"
            checked={vadAutoSensitivity}
            onCheckedChange={(nextVal) => {
              setVadAutoSensitivity(nextVal);
              audioProcessor.updateConfig({ vadAutoSensitivity: nextVal, vadSensitivity });
            }}
          />
        </div>

        {/* Dual-Color Volume Bar & Interactive Slider */}
        <div className="space-y-1.5 pt-1">
          <div className="relative w-full h-3 rounded-full overflow-hidden bg-background-darkest border border-white/10">
            {vadAutoSensitivity ? (
              <div className="absolute inset-0 bg-background-darker/60" />
            ) : (
              <div className="absolute inset-0 flex">
                <div
                  className="h-full bg-amber-500/20 transition-all duration-75"
                  style={{ width: `${vadSensitivity * 100}%` }}
                />
                <div className="h-full bg-emerald-500/20 flex-1" />
              </div>
            )}

            {micLevel > 0 &&
              (vadAutoSensitivity ? (
                <div
                  className={`absolute top-0 bottom-0 left-0 transition-all duration-75 ${
                    vadLiveState.isSpeaking || vadLiveState.gateOpen
                      ? 'bg-emerald-500 shadow-[0_0_10px_rgba(16,185,129,0.6)]'
                      : 'bg-white/15'
                  }`}
                  style={{ width: `${micLevel}%` }}
                />
              ) : (
                <>
                  <div
                    className="absolute top-0 bottom-0 left-0 bg-amber-500 transition-all duration-75 shadow-[0_0_8px_rgba(245,158,11,0.6)]"
                    style={{ width: `${Math.min(micLevel, vadSensitivity * 100)}%` }}
                  />
                  {micLevel > vadSensitivity * 100 && (
                    <div
                      className="absolute top-0 bottom-0 bg-emerald-500 transition-all duration-75 shadow-[0_0_8px_rgba(16,185,129,0.7)]"
                      style={{
                        left: `${vadSensitivity * 100}%`,
                        width: `${Math.min(micLevel - vadSensitivity * 100, 100 - vadSensitivity * 100)}%`,
                      }}
                    />
                  )}
                </>
              ))}
          </div>

          <div className="relative h-4 -mt-3.5">
            <Slider
              min={0.05}
              max={0.95}
              step={0.01}
              value={[vadSensitivity]}
              disabled={vadAutoSensitivity}
              onValueChange={([val]) => {
                setVadSensitivity(val);
                audioProcessor.updateConfig({ vadSensitivity: val });
              }}
              className={`absolute inset-0 w-full opacity-0 z-10 ${
                vadAutoSensitivity ? 'cursor-not-allowed pointer-events-none' : 'cursor-grab active:cursor-grabbing'
              }`}
            />

            {!vadAutoSensitivity && (
              <div
                className="absolute top-1/2 -translate-y-1/2 -translate-x-1/2 w-4 h-4 bg-white rounded-full shadow-lg border border-black/20 pointer-events-none transition-all duration-75 hover:scale-110"
                style={{ left: `${vadSensitivity * 100}%` }}
              />
            )}
          </div>

          <div className="flex justify-between items-center text-[10px] text-gray-500 font-mono pt-0.5">
            <span>-100 dB</span>
            <span className={`font-semibold ${vadAutoSensitivity ? 'text-brand-400' : 'text-gray-300'}`}>
              {vadAutoSensitivity ? 'Automático' : `${Math.round(-100 + vadSensitivity * 100)} dB`}
            </span>
            <span>0 dB</span>
          </div>
        </div>
      </div>

      {/* Noise Suppression & Audio Processing */}
      <SettingsGroup>
        <SettingsRow
          label="Redução de ruído"
          description="Reduz o ruído de fundo do seu microfone."
          control={
            <DropdownSelect
              className="w-56 flex-shrink-0"
              align="right"
              value={audioProcessingMode}
              onChange={(val: any) => {
                setAudioProcessingMode(val);
                audioProcessor.updateConfig({ mode: val });
              }}
              options={[
                { value: 'rnnoise_silero', label: 'RNNoise + Silero VAD' },
                { value: 'webrtc', label: 'Padrão' },
                { value: 'none', label: 'Nenhum' },
              ]}
            />
          }
        />

        <SettingsRow
          label="Cancelamento de Eco"
          description="Impede que o áudio das caixas de som retorne ao microfone criando microfonia."
          control={
            <SquishSwitch
              aria-label="Cancelamento de Eco"
              checked={echoCancellation}
              onCheckedChange={setEchoCancellation}
            />
          }
        />

        <SettingsRow
          label="Controle Automático de Ganho"
          description="Normaliza o volume da voz automaticamente."
          control={
            <SquishSwitch
              aria-label="Controle Automático de Ganho"
              checked={autoGainControl}
              onCheckedChange={setAutoGainControl}
            />
          }
        />

        <SettingsRow
          label="Mostrar usuários na barra de voz"
          description="Exibe fotos e animação de fala dos participantes conectados abaixo do nome da chamada."
          control={
            <SquishSwitch
              aria-label="Mostrar usuários na barra de voz"
              checked={showVoiceUsersInBar}
              onCheckedChange={setShowVoiceUsersInBar}
            />
          }
        />
      </SettingsGroup>

      {/* Modo de Entrada (Aberto / Push to Talk) */}
      <div className="space-y-2">
        <span className={`${MODAL_TOGGLE_HEADER_CLASS} block`}>Modo de Entrada</span>
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
          {[
            {
              mode: 'activity' as const,
              title: 'Aberto',
              subtitle: 'Atividade de voz contínua',
              icon: Mic,
            },
            {
              mode: 'ptt' as const,
              title: 'Push to Talk',
              subtitle: 'Aperte para falar',
              icon: Radio,
            },
          ].map(({ mode, title, subtitle, icon: Icon }) => {
            const active = inputMode === mode;
            return (
              <button
                key={mode}
                type="button"
                onClick={() => handleInputModeChange(mode)}
                className={`flex items-center justify-between p-3 rounded-xl border transition-all cursor-pointer ${
                  active
                    ? 'bg-brand-500/10 border-brand-500/50 text-white shadow-sm shadow-brand-500/10'
                    : 'bg-background-darker/60 border-white/5 text-gray-300 hover:bg-white/5'
                }`}
              >
                <div className="flex items-center gap-2.5">
                  <div
                    className={`w-7 h-7 rounded-lg flex items-center justify-center ${
                      active ? 'bg-brand-500/20 text-brand-400' : 'bg-white/5 text-gray-400'
                    }`}
                  >
                    <Icon className="w-3.5 h-3.5" />
                  </div>
                  <div className="text-left">
                    <span className="text-xs font-bold block">{title}</span>
                    <span className="text-[10px] text-gray-400 block">{subtitle}</span>
                  </div>
                </div>
                <div
                  className={`w-4 h-4 rounded-full border flex items-center justify-center transition-colors ${
                    active ? 'border-brand-400 bg-brand-500' : 'border-gray-500 bg-transparent'
                  }`}
                >
                  {active && <div className="w-1.5 h-1.5 rounded-full bg-white" />}
                </div>
              </button>
            );
          })}
        </div>
      </div>

      <div className={MODAL_DIVIDER_CLASS} />

      {/* Webcam & Video Section with Live Preview */}
      <div className="flex flex-col sm:flex-row gap-4 items-stretch sm:items-center">
        <div className="relative w-full sm:w-60 shrink-0 aspect-video rounded-xl overflow-hidden bg-black/40 border border-white/5 flex items-center justify-center">
          <video
            ref={cameraVideoRef}
            autoPlay
            playsInline
            muted
            className={`w-full h-full object-cover ${isTestingCamera ? 'block' : 'hidden'}`}
          />
          {!isTestingCamera && (
            <div className="text-center p-3 text-gray-500 space-y-1">
              <VideoOff className="w-6 h-6 mx-auto text-gray-600" />
              <span className="text-[11px] block text-gray-400 font-semibold">Preview desativado</span>
            </div>
          )}
        </div>

        <div className="flex-1 min-w-0 space-y-3">
          <div>
            <label className={MODAL_FIELD_LABEL_CLASS}>Dispositivo de Vídeo</label>
            <DropdownSelect
              prefixIcon={<Video className="w-4 h-4" />}
              value={selectedVideoDevice}
              onChange={(val) => handleDeviceChange('video', val)}
              options={
                videoDevices.length > 0
                  ? videoDevices.map((d) => ({
                      value: d.deviceId,
                      label: d.label || `Câmera (${d.deviceId.slice(0, 6)})`,
                    }))
                  : [{ value: '', label: 'Nenhuma câmera detectada' }]
              }
              placeholder="Nenhuma câmera detectada"
            />
          </div>

          <ModalButton
            type={isTestingCamera ? 'error' : 'primary'}
            size="small"
            fullWidth
            onClick={isTestingCamera ? stopCameraTest : startCameraTest}
            disabled={videoDevices.length === 0 && !isTestingCamera}
          >
            {isTestingCamera ? 'Parar Teste de Vídeo' : 'Testar Câmera'}
          </ModalButton>
        </div>
      </div>
    </div>
  );
};
