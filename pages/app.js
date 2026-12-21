const REPO = 'Thiagoalfs/zerovc';
const RELEASES_LATEST_API = `https://api.github.com/repos/${REPO}/releases/latest`;
const RELEASES_LATEST_URL = `https://github.com/${REPO}/releases/latest`;

const LINUX_FORMATS = {
  deb: {
    label: '.deb',
    distro: 'Debian / Ubuntu',
    fileName: 'ZeroVC.deb',
    buttonLabel: 'Baixar ZeroVC (.deb)',
    cmd: 'sudo apt install ./ZeroVC.deb',
  },
  rpm: {
    label: '.rpm',
    distro: 'Fedora / openSUSE',
    fileName: 'ZeroVC.rpm',
    buttonLabel: 'Baixar ZeroVC (.rpm)',
    cmd: 'sudo dnf install ./ZeroVC.rpm',
  },
  pacman: {
    label: 'Arch',
    distro: 'Arch / Manjaro',
    fileName: 'ZeroVC.pacman',
    buttonLabel: 'Baixar ZeroVC (.pacman)',
    cmd: 'sudo pacman -U ZeroVC.pacman',
  },
  appimage: {
    label: 'AppImage',
    distro: 'Universal',
    fileName: 'ZeroVC.AppImage',
    buttonLabel: 'Baixar ZeroVC AppImage',
    cmd: 'chmod +x ZeroVC.AppImage && ./ZeroVC.AppImage',
  },
};

const PLATFORM_SPECS = {
  windows: {
    name: 'Windows',
    arch: 'x64 · Instalador .exe',
    fileName: 'ZeroVC-Setup.exe',
    buttonLabel: 'Baixar para Windows',
    highlights: [
      'Cliente nativo em Rust + GPUI leve e responsivo',
      'Áudio 48 kHz com supressão neural RNNoise local',
      'Captura de tela a 60 FPS com isolamento WASAPI sem eco',
      'Atualizações automáticas via GitHub Releases',
    ],
  },
  linux: {
    name: 'Linux',
    arch: 'x64 · .deb, .rpm, Arch e AppImage',
    highlights: [
      'Cliente nativo em Rust + GPUI com suporte a Wayland e X11',
      'Áudio nativo 48 kHz + RNNoise rodando no dispositivo',
      'Captura PipeWire/PulseAudio com auto-exclusão da saída própria',
      'Pacotes nativos para Debian, Fedora, Arch e AppImage universal',
    ],
  },
  android: {
    name: 'Android',
    arch: 'ARM64 · .apk nativo',
    fileName: 'ZeroVC.apk',
    buttonLabel: 'Baixar para Android',
    highlights: [
      'App nativo Kotlin + Jetpack Compose com core Rust via UniFFI',
      'Login direto no app com suporte a 2FA e servidor self-hosted',
      'Chamadas de voz LiveKit com baixa latência',
      'Instalação direta via APK assinado no GitHub Releases',
    ],
  },
};

const LINUX_DISTRO_MATCHERS = [
  { pattern: /\bubuntu\b/i, format: 'deb', name: 'Ubuntu' },
  { pattern: /\blinux\s*mint\b|\bmint\b/i, format: 'deb', name: 'Linux Mint' },
  { pattern: /\bpop!?_?os\b/i, format: 'deb', name: 'Pop!_OS' },
  { pattern: /\belementary\b/i, format: 'deb', name: 'elementary OS' },
  { pattern: /\bzorin\b/i, format: 'deb', name: 'Zorin OS' },
  { pattern: /\bkali\b/i, format: 'deb', name: 'Kali Linux' },
  { pattern: /\bdebian\b/i, format: 'deb', name: 'Debian' },
  { pattern: /\bfedora\b/i, format: 'rpm', name: 'Fedora' },
  { pattern: /\bopensuse\b|\bsuse\b/i, format: 'rpm', name: 'openSUSE' },
  { pattern: /\bcentos\b/i, format: 'rpm', name: 'CentOS' },
  { pattern: /\brockylinux\b|\brocky\b/i, format: 'rpm', name: 'Rocky Linux' },
  { pattern: /\balmalinux\b/i, format: 'rpm', name: 'AlmaLinux' },
  { pattern: /\brhel\b|\bred\s*hat\b/i, format: 'rpm', name: 'Red Hat' },
  { pattern: /\bmanjaro\b/i, format: 'pacman', name: 'Manjaro' },
  { pattern: /\bendeavouros\b/i, format: 'pacman', name: 'EndeavourOS' },
  { pattern: /\bgaruda\b/i, format: 'pacman', name: 'Garuda' },
  { pattern: /\bcachyos\b/i, format: 'pacman', name: 'CachyOS' },
  { pattern: /\barch\s*linux\b|\barchlinux\b|\barch\b/i, format: 'pacman', name: 'Arch Linux' },
];

function detectPlatform() {
  const rawUa = navigator.userAgent || '';
  const ua = rawUa.toLowerCase();
  if (/android/i.test(ua)) return { os: 'android', linuxFormat: 'appimage', distroName: null };
  if (/linux/i.test(ua)) {
    for (const m of LINUX_DISTRO_MATCHERS) {
      if (m.pattern.test(rawUa)) return { os: 'linux', linuxFormat: m.format, distroName: m.name };
    }
    return { os: 'linux', linuxFormat: 'appimage', distroName: null };
  }
  return { os: 'windows', linuxFormat: 'appimage', distroName: null };
}

function formatBytes(bytes) {
  if (!bytes || bytes <= 0) return '';
  const mb = bytes / (1024 * 1024);
  return `${mb.toFixed(1)} MB`;
}

async function fetchLatestRelease() {
  try {
    const res = await fetch(RELEASES_LATEST_API, {
      headers: { Accept: 'application/vnd.github+json' },
    });
    if (!res.ok) return null;
    const data = await res.json();
    const assets = {};
    for (const asset of data.assets || []) {
      assets[asset.name] = {
        url: asset.browser_download_url,
        size: asset.size,
      };
    }
    return {
      tag: data.tag_name || '',
      htmlUrl: data.html_url || RELEASES_LATEST_URL,
      assets,
    };
  } catch {
    return null;
  }
}

function initHeaderScroll() {
  const header = document.querySelector('[data-scroll-header]');
  if (!header) return;
  const onScroll = () => header.classList.toggle('scrolled', window.scrollY > 14);
  onScroll();
  window.addEventListener('scroll', onScroll, { passive: true });
}

function updateVersionBadges(tag) {
  if (!tag) return;
  document.querySelectorAll('[data-version-badge]').forEach((el) => {
    el.textContent = tag;
  });
}

function initLandingPage(releasePromise) {
  const detected = detectPlatform();
  const label =
    detected.os === 'android'
      ? 'Baixar para Android'
      : detected.os === 'linux'
      ? 'Baixar para Linux'
      : 'Baixar para Windows';

  const heroCta = document.getElementById('hero-download-cta');
  const closingCta = document.getElementById('closing-download-cta');
  [heroCta, closingCta].forEach((el) => {
    if (!el) return;
    const textNode = el.querySelector('span');
    if (textNode) textNode.textContent = label;
    el.href = `download.html?os=${detected.os}`;
  });

  releasePromise.then((release) => {
    if (!release) return;
    updateVersionBadges(release.tag);
    if (detected.os === 'windows' && release.assets['ZeroVC-Setup.exe']) {
      [heroCta, closingCta].forEach((el) => {
        if (el) el.href = release.assets['ZeroVC-Setup.exe'].url;
      });
    } else if (detected.os === 'android' && release.assets['ZeroVC.apk']) {
      [heroCta, closingCta].forEach((el) => {
        if (el) el.href = release.assets['ZeroVC.apk'].url;
      });
    }
  });

  // Interactive Stage
  const stageBody = document.getElementById('stage-root');
  if (stageBody) {
    let activeChannel = 'voz';
    let muted = false;
    let deafened = false;
    let screenOn = false;

    const messages = {
      geral: [
        { initial: 'M', color: 'bg-emerald', author: 'Marina', time: 'Hoje às 21:04', text: 'Alguém cola na sala de voz pra testar o servidor novo?' },
        { initial: 'L', color: 'bg-amber', author: 'Lucas', time: 'Hoje às 21:05', text: 'Conectei pelo app nativo, áudio cristalino e zero eco.' },
      ],
      novidades: [
        { initial: 'Z', color: 'bg-blue', author: 'ZeroVC', time: 'Hoje às 10:00', text: 'Desktop em Rust + GPUI e Android nativo disponíveis no GitHub Releases.' },
        { initial: 'M', color: 'bg-emerald', author: 'Marina', time: 'Hoje às 10:02', text: 'Basta apontar o IP do servidor na tela de login.' },
      ],
    };

    const renderStage = () => {
      stageBody.querySelectorAll('[data-stage-channel]').forEach((btn) => {
        btn.classList.toggle('active', btn.dataset.stageChannel === activeChannel);
      });

      const stageMain = document.getElementById('stage-main');
      const voicePane = document.getElementById('stage-voice-pane');
      const chatPane = document.getElementById('stage-chat-pane');
      const titlebarLabel = document.getElementById('stage-titlebar-label');
      const svDotYou = document.getElementById('sv-dot-you');
      const dockStatusLabel = document.getElementById('dock-status-label');
      const dockBtnMute = document.getElementById('dock-btn-mute');
      const dockBtnDeafen = document.getElementById('dock-btn-deafen');

      const effMuted = muted || deafened;
      if (svDotYou) svDotYou.classList.toggle('speaking', !effMuted);
      if (dockStatusLabel) dockStatusLabel.textContent = deafened ? 'Ensurdecido' : muted ? 'Mutado' : 'Online';
      if (dockBtnMute) dockBtnMute.classList.toggle('danger', effMuted);
      if (dockBtnDeafen) dockBtnDeafen.classList.toggle('danger', deafened);

      if (activeChannel === 'voz') {
        if (stageMain) stageMain.classList.add('mode-voice');
        if (titlebarLabel) titlebarLabel.textContent = 'ZeroVC  •  Palco de Voz';
        voicePane.classList.remove('hidden');
        chatPane.classList.add('hidden');

        const youTile = document.getElementById('tile-you');
        const youMeta = document.getElementById('tile-you-meta');
        const screenTile = document.getElementById('tile-screen');
        const btnMute = document.getElementById('stage-btn-mute');
        const btnDeafen = document.getElementById('stage-btn-deafen');
        const btnScreen = document.getElementById('stage-btn-screen');

        if (youTile) youTile.classList.toggle('speaking', !effMuted);
        if (youMeta) youMeta.textContent = deafened ? 'Ensurdecido' : muted ? 'Mutado' : 'Falando';
        if (voicePane) voicePane.classList.toggle('has-spotlight', screenOn);
        if (screenTile) screenTile.classList.toggle('hidden', !screenOn);
        if (btnMute) btnMute.classList.toggle('danger', effMuted);
        if (btnDeafen) btnDeafen.classList.toggle('danger', deafened);
        if (btnScreen) btnScreen.classList.toggle('active', screenOn);
      } else {
        if (stageMain) stageMain.classList.remove('mode-voice');
        if (titlebarLabel) titlebarLabel.textContent = `ZeroVC  •  #${activeChannel}`;
        voicePane.classList.add('hidden');
        chatPane.classList.remove('hidden');
        const welcomeTitle = document.getElementById('stage-chat-welcome-title');
        const welcomeSub = document.getElementById('stage-chat-welcome-sub');
        const list = document.getElementById('stage-chat-list');
        const input = document.getElementById('stage-chat-input');
        if (welcomeTitle) welcomeTitle.textContent = `Bem-vindo a #${activeChannel}!`;
        if (welcomeSub) welcomeSub.textContent = `Esse é o começo do canal #${activeChannel}.`;
        if (input) input.placeholder = `Conversar em #${activeChannel}`;
        if (list) {
          list.innerHTML = messages[activeChannel]
            .map(
              (m) => `
              <div class="chat-msg">
                <span class="avatar avatar-sm ${m.color}">${m.initial}</span>
                <div>
                  <div class="chat-msg-head">
                    <span class="chat-msg-author">${escapeHtml(m.author)}</span>
                    <span class="chat-msg-time">${m.time}</span>
                  </div>
                  <p class="chat-msg-text">${escapeHtml(m.text)}</p>
                </div>
              </div>`
            )
            .join('');
          list.scrollTop = list.scrollHeight;
        }
      }
    };

    stageBody.querySelectorAll('[data-stage-channel]').forEach((btn) => {
      btn.addEventListener('click', () => {
        activeChannel = btn.dataset.stageChannel;
        renderStage();
      });
    });

    const toggleMute = () => { muted = !muted; renderStage(); };
    const toggleDeafen = () => { deafened = !deafened; renderStage(); };
    document.getElementById('stage-btn-mute')?.addEventListener('click', toggleMute);
    document.getElementById('dock-btn-mute')?.addEventListener('click', toggleMute);
    document.getElementById('stage-btn-deafen')?.addEventListener('click', toggleDeafen);
    document.getElementById('dock-btn-deafen')?.addEventListener('click', toggleDeafen);
    document.getElementById('stage-btn-screen')?.addEventListener('click', () => {
      screenOn = !screenOn;
      renderStage();
    });
    document.getElementById('stage-chat-form')?.addEventListener('submit', (e) => {
      e.preventDefault();
      if (activeChannel === 'voz') return;
      const input = document.getElementById('stage-chat-input');
      const text = (input?.value || '').trim();
      if (!text) return;
      const now = new Date();
      const time = `Hoje às ${String(now.getHours()).padStart(2, '0')}:${String(now.getMinutes()).padStart(2, '0')}`;
      messages[activeChannel].push({ initial: 'V', color: 'bg-indigo', author: 'Você', time, text });
      if (messages[activeChannel].length > 5) messages[activeChannel].shift();
      input.value = '';
      renderStage();
    });

    renderStage();
  }

  // Architecture demos: RNNoise
  const VOICE_BARS_CLEAN = [10, 14, 24, 48, 72, 86, 62, 34, 16, 12, 22, 58, 92, 78, 44, 18, 12, 10, 30, 68, 84, 52, 26, 14, 10, 12, 10, 10];
  const VOICE_BARS_RAW = [42, 54, 48, 66, 84, 94, 76, 60, 46, 52, 58, 74, 98, 86, 68, 50, 44, 48, 56, 82, 92, 70, 54, 48, 40, 52, 46, 42];
  const eqWrap = document.getElementById('rnnoise-bars');
  if (eqWrap) {
    const renderBars = (mode) => {
      eqWrap.classList.toggle('raw', mode === 'raw');
      const heights = mode === 'raw' ? VOICE_BARS_RAW : VOICE_BARS_CLEAN;
      eqWrap.innerHTML = heights
        .map((h, i) => `<span class="eq-bar pub-eq-bar" style="height:${Math.round(h * 0.7)}px;animation-delay:${(i % 7) * 80}ms"></span>`)
        .join('');
    };
    renderBars('active');
    document.querySelectorAll('[data-rnnoise-tab]').forEach((btn) => {
      btn.addEventListener('click', () => {
        document.querySelectorAll('[data-rnnoise-tab]').forEach((b) => b.classList.toggle('active', b === btn));
        renderBars(btn.dataset.rnnoiseTab);
      });
    });
  }

  // Architecture demos: Screen Share Capture Backend
  const backends = {
    windows: {
      engine: 'WASAPI Process Loopback',
      captured: 'Jogo ou janela selecionada (48 kHz estéreo)',
      excluded: 'Processo ZeroVC.exe excluído na captura',
      detail: 'Isolamento nativo por PID no Windows sem precisar de cabos virtuais.',
    },
    linux: {
      engine: 'PipeWire Native Node',
      captured: 'Stream da aplicação capturado sem alterar o sink padrão',
      excluded: 'Sink do próprio ZeroVC ignorado automaticamente',
      detail: 'Roteamento direto no PipeWire sem eco nem retorno de voz dos amigos.',
    },
  };
  document.querySelectorAll('[data-backend-tab]').forEach((btn) => {
    btn.addEventListener('click', () => {
      document.querySelectorAll('[data-backend-tab]').forEach((b) => b.classList.toggle('active', b === btn));
      const b = backends[btn.dataset.backendTab];
      if (!b) return;
      document.getElementById('backend-engine').textContent = b.engine;
      document.getElementById('backend-captured').textContent = b.captured;
      document.getElementById('backend-excluded').textContent = b.excluded;
      document.getElementById('backend-detail').textContent = b.detail;
    });
  });

  // Architecture demos: E2EE
  const e2eeBox = document.getElementById('e2ee-box');
  document.querySelectorAll('[data-e2ee-tab]').forEach((btn) => {
    btn.addEventListener('click', () => {
      const mode = btn.dataset.e2eeTab;
      document.querySelectorAll('[data-e2ee-tab]').forEach((b) => b.classList.toggle('active', b === btn));
      if (!e2eeBox) return;
      e2eeBox.classList.toggle('device', mode === 'device');
      if (mode === 'device') {
        e2eeBox.innerHTML = `
          <div class="demo-top">
            <span class="demo-label">Marina · #geral</span>
            <span class="badge-green font-mono">Decifrado localmente</span>
          </div>
          <p class="chapter-p" style="margin-top:0.5rem;color:#f3f4f6">"Subi o servidor privado da partida. O IP está no grupo."</p>`;
      } else {
        e2eeBox.innerHTML = `
          <div class="demo-top">
            <span class="badge-blue font-mono">O que o servidor enxerga</span>
            <span class="demo-sub font-mono">AES-256-CBC + HMAC</span>
          </div>
          <div class="cipher-text font-mono">{"alg":"m.megolm.v1.aes-sha2","sid":"9fK2mP...q8R","ciphertext":"AwgAEk4x9vQ2mK7pL0x8T3nR5bW1yC6dF9hJ2kM4pS7vX0zA8=="}</div>`;
      }
    });
  });

  // Architecture demos: PTT
  const pttBtn = document.getElementById('ptt-btn');
  if (pttBtn) {
    let pttOn = false;
    pttBtn.addEventListener('click', () => {
      pttOn = !pttOn;
      pttBtn.classList.toggle('active', pttOn);
      pttBtn.setAttribute('aria-pressed', String(pttOn));
      document.getElementById('ptt-icon')?.classList.toggle('live', pttOn);
      const title = document.getElementById('ptt-title');
      const sub = document.getElementById('ptt-sub');
      if (title) title.textContent = pttOn ? 'Transmitindo voz' : 'Microfone em espera';
      if (sub) sub.textContent = pttOn ? 'PTT ativo em qualquer janela' : 'Atalho global no desktop';
    });
  }
}

function initDownloadPage(releasePromise) {
  const params = new URLSearchParams(window.location.search);
  const detected = detectPlatform();
  const osParam = params.get('os');
  let selectedOs = PLATFORM_SPECS[osParam] ? osParam : detected.os;
  let linuxFormat = detected.linuxFormat;
  let releaseData = null;

  const renderDownload = () => {
    const spec = PLATFORM_SPECS[selectedOs];
    document.querySelectorAll('[data-platform-tab]').forEach((btn) => {
      btn.classList.toggle('active', btn.dataset.platformTab === selectedOs);
    });

    document.getElementById('dl-name').textContent = spec.name;
    document.getElementById('dl-arch').textContent = spec.arch;

    const detectedBadge = document.getElementById('dl-detected');
    if (detectedBadge) {
      const show = selectedOs === detected.os;
      detectedBadge.classList.toggle('hidden', !show);
      if (show) {
        detectedBadge.textContent =
          selectedOs === 'linux' && detected.distroName
            ? `Detectado: ${detected.distroName}`
            : 'Seu sistema';
      }
    }

    const formatRow = document.getElementById('dl-format-row');
    const cmdBox = document.getElementById('dl-cmd-box');
    const cta = document.getElementById('dl-cta');
    const ctaText = document.getElementById('dl-cta-text');
    const sizeText = document.getElementById('dl-size');

    let fileName = spec.fileName;
    let btnLabel = spec.buttonLabel;

    if (selectedOs === 'linux') {
      formatRow.classList.remove('hidden');
      cmdBox.classList.remove('hidden');
      const fmt = LINUX_FORMATS[linuxFormat];
      fileName = fmt.fileName;
      btnLabel = fmt.buttonLabel;
      document.getElementById('dl-cmd-code').textContent = fmt.cmd;
      document.querySelectorAll('[data-linux-format]').forEach((btn) => {
        btn.classList.toggle('active', btn.dataset.linuxFormat === linuxFormat);
      });
    } else {
      formatRow.classList.add('hidden');
      cmdBox.classList.add('hidden');
    }

    const asset = releaseData?.assets?.[fileName];
    cta.href = asset?.url || releaseData?.htmlUrl || RELEASES_LATEST_URL;
    ctaText.textContent = btnLabel;
    sizeText.textContent = asset?.size ? `${fileName} · ${formatBytes(asset.size)}` : fileName;

    const highlightsEl = document.getElementById('dl-highlights');
    highlightsEl.innerHTML = spec.highlights
      .map(
        (item) =>
          `<li><span class="check" aria-hidden="true"><svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><polyline points="20 6 9 17 4 12"/></svg></span><span>${escapeHtml(item)}</span></li>`
      )
      .join('');
  };

  document.querySelectorAll('[data-platform-tab]').forEach((btn) => {
    btn.addEventListener('click', () => {
      selectedOs = btn.dataset.platformTab;
      renderDownload();
    });
  });

  document.querySelectorAll('[data-linux-format]').forEach((btn) => {
    btn.addEventListener('click', () => {
      linuxFormat = btn.dataset.linuxFormat;
      renderDownload();
    });
  });

  const copyBtn = document.getElementById('dl-copy-btn');
  copyBtn?.addEventListener('click', () => {
    const cmd = LINUX_FORMATS[linuxFormat].cmd;
    navigator.clipboard?.writeText(cmd).catch(() => {});
    copyBtn.textContent = 'Copiado!';
    setTimeout(() => {
      copyBtn.textContent = 'Copiar';
    }, 1800);
  });

  renderDownload();

  releasePromise.then((release) => {
    if (!release) return;
    releaseData = release;
    updateVersionBadges(release.tag);
    const allReleases = document.getElementById('dl-all-releases');
    if (allReleases) allReleases.href = release.htmlUrl;
    renderDownload();
  });
}

function escapeHtml(str) {
  return String(str)
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;');
}

document.addEventListener('DOMContentLoaded', () => {
  initHeaderScroll();
  const releasePromise = fetchLatestRelease();
  const page = document.body.dataset.page;
  if (page === 'landing') initLandingPage(releasePromise);
  if (page === 'download') initDownloadPage(releasePromise);
});
