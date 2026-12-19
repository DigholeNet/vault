(() => {
  const button = document.getElementById('language');
  const copy = document.getElementById('copy');
  const status = document.getElementById('copy-status');
  const themeButton = document.getElementById('theme-toggle');
  const themeLabel = document.getElementById('theme-label');
  function updateThemeControl() {
    const dark = window.vaultTheme?.get() === 'dark';
    themeLabel.textContent = dark ? 'Light' : 'Dark';
    const label = language === 'zh'
      ? (dark ? '切换浅色风格' : '切换深色风格')
      : (dark ? 'Switch to light theme' : 'Switch to dark theme');
    themeButton.setAttribute('aria-label', label);
    themeButton.title = label;
  }
  themeButton.addEventListener('click', () => {
    window.vaultTheme.set(window.vaultTheme.get() === 'dark' ? 'light' : 'dark');
  });
  window.addEventListener('vault-theme-change', updateThemeControl);
  let language = 'zh';
  try { language = localStorage.getItem('vault-language') || (navigator.language.startsWith('zh') ? 'zh' : 'en'); } catch {}
  if (!['zh', 'en'].includes(language)) language = 'zh';
  let selectedLinuxArch = 'amd64';
  const preview = document.querySelector('.preview-dialog');
  document.querySelectorAll('.client-shot-surface').forEach(link => {
    link.addEventListener('click', event => {
      if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || !preview.showModal) return;
      event.preventDefault();
      const card = link.closest('figure');
      const caption = ['figcaption span', 'strong'].map(tag => card.querySelector(tag).textContent).join(' · ');
      preview.querySelector('strong').textContent = caption;
      preview.querySelector('img').src = link.href;
      preview.showModal();
    });
  });
  preview.addEventListener('click', event => {
    if (event.target === preview) preview.close();
  });
  const linuxDialog = document.getElementById('linux-download-dialog');
  const linuxDialogTitle = document.getElementById('linux-dialog-title');
  const linuxDialogClose = document.getElementById('linux-dialog-close');
  function updateLinuxDialog() {
    const archLabel = selectedLinuxArch[0].toUpperCase() + selectedLinuxArch.slice(1);
    linuxDialogTitle.textContent = `Edge · ${archLabel}`;
    linuxDialogClose.setAttribute('aria-label', language === 'zh' ? '关闭下载窗口' : 'Close download dialog');
    linuxDialog.querySelectorAll('[data-linux-component]').forEach(link => {
      const format = link.dataset.linuxFormat === 'deb' ? '' : `${link.dataset.linuxFormat}-`;
      link.dataset.releaseAsset = `${link.dataset.linuxComponent}-${format}${selectedLinuxArch}`;
    });
  }
  function renderPackageCard(card, available, arches = []) {
    card.querySelector('.download-format').hidden = !available;
    const description = card.querySelector('[data-package]');
    const copy = description.dataset;
    if (!available) {
      description.textContent = copy[language];
    } else if (arches.length === 1) {
      description.textContent = language === 'zh'
        ? `当前仅提供 ${arches[0]} 安装包，请确认设备架构匹配。`
        : `Only ${arches[0]} packages are available. Check your CPU architecture before downloading.`;
    } else {
      description.textContent = language === 'zh' ? copy.availableZh : copy.availableEn;
    }
  }
  function renderLinuxPackages(release) {
    const arches = ['amd64', 'arm64'];
    const formats = [['', 'DEB'], ['rpm-', 'RPM'], ['binary-', 'TAR.GZ']];
    document.querySelectorAll('[data-linux-fallback]').forEach(fallback => {
      const component = fallback.dataset.linuxFallback;
      const actions = fallback.parentElement;
      const available = (arch, prefix) => release.assets[component + '-' + prefix + arch];
      const hasArch = arch => formats.some(([prefix]) => available(arch, prefix));
      const labels = formats.filter(([prefix]) => arches.some(arch => available(arch, prefix)));
      const card = actions.closest('article');
      const availableArches = arches.filter(hasArch);
      const platform = component === 'edge' ? 'edge' : 'Linux server';
      card.querySelector('.download-requirement').textContent =
        [platform, availableArches.join(' / ')].filter(Boolean).join(' · ');
      const badge = card.querySelector('.download-format');
      badge.textContent = labels.map(([, label]) => label).join(' / ');
      renderPackageCard(card, labels.length > 0, availableArches);
      fallback.hidden = labels.length > 0;
      fallback.href = release.url;
      actions.querySelectorAll('[data-linux-arch]').forEach(button => {
        const arch = button.dataset.linuxArch;
        button.hidden = !hasArch(arch);
        button.querySelector('span').textContent = (language === 'zh' ? '下载 ' : 'Download ') + arch;
      });
      const divider = actions.querySelector('.package-supernode-divider');
      if (divider) divider.hidden = !arches.every(hasArch);
    });
    document.querySelectorAll('[data-package-guide]').forEach(guide => {
      const ref = release.version ? encodeURIComponent(release.version) : 'main';
      guide.href = `https://github.com/DigholeNet/vault/blob/${ref}/${guide.dataset.packageGuide}/README.md#configuration`;
      guide.textContent = (release.version ? release.version + ' · ' : '') + guide.dataset[language];
    });
  }
  function renderRelease() {
    const release = window.vaultRelease || { assets: {}, url: 'https://github.com/DigholeNet/vault/releases' };
    document.getElementById('hero-release-version').textContent = release.version || 'DEV';
    if (release.version) {
      document.getElementById('hero-release-description').textContent = language === 'zh'
        ? '正式版已发布 · ' + release.published
        : 'Stable release · ' + release.published;
    }
    const labels = language === 'zh'
      ? { android: '下载 APK', macos: '下载 macOS ZIP' }
      : { android: 'Download APK', macos: 'Download macOS ZIP' };
    const formatLabels = { deb: 'DEB', rpm: 'RPM', binary: 'Binary (.tar.gz)' };
    document.querySelectorAll('[data-release-asset]').forEach(link => {
      const key = link.dataset.releaseAsset;
      const asset = release.assets[key];
      link.href = asset || release.url;
      if (link.matches('.download-action') && (key === 'android' || key === 'macos')) {
        renderPackageCard(link.closest('article'), Boolean(asset));
      }
      if (key.startsWith('edge-') || key.startsWith('supernode-')) {
        link.hidden = !asset;
        if (!asset) return;
      }
      const label = link.querySelector('.download-label');
      if (label) {
        const fallback = language === 'zh' ? '查看发布页' : 'View releases';
        label.textContent = asset ? (formatLabels[link.dataset.linuxFormat] || labels[key] || fallback) : fallback;
      }
    });
    renderLinuxPackages(release);
    document.getElementById('release-notes').href = release.url;
    if (release.version) {
      document.getElementById('release-status').textContent = release.version + ' · ' + release.published;
      document.getElementById('release-description').textContent = language === 'zh'
        ? '以下入口来自最新正式 Release。若某个平台没有对应安装包，请查看发布说明或从源码构建。'
        : 'These links come from the latest stable release. If an asset is unavailable for your platform, check release notes or build from source.';
    }
    const qr = document.querySelector('.android-qr-link');
    const qrAction = release.assets.android ? labels.android : (language === 'zh' ? '查看 Android 发布页' : 'View Android releases');
    qr.setAttribute('aria-label', qrAction);
    qr.querySelector('img').alt = qrAction + (language === 'zh' ? '二维码' : ' QR code');
    document.getElementById('android-qr-caption').textContent = release.assets.android
      ? (language === 'zh' ? '扫码下载同一 APK' : 'Scan to download the same APK')
      : (language === 'zh' ? '扫码查看发布页' : 'Scan to view releases');
  }
  function render() {
    updateThemeControl();
    document.documentElement.lang = language === 'zh' ? 'zh-CN' : 'en';
    document.querySelectorAll('[data-label-zh][data-label-en]').forEach(element => {
      const label = language === 'zh' ? element.dataset.labelZh : element.dataset.labelEn;
      element.setAttribute(element.matches('img') ? 'alt' : 'aria-label', label);
    });
    document.querySelectorAll('[data-zh][data-en]').forEach(element => {
      const parts = element.dataset[language].split('<br>');
      element.replaceChildren();
      parts.forEach((part, index) => {
        if (index) element.append(document.createElement('br'));
        element.append(document.createTextNode(part));
      });
    });
    updateLinuxDialog();
    renderRelease();
    button.textContent = language === 'zh' ? 'EN ↗' : '中文 ↗';
    button.setAttribute('aria-label', language === 'zh' ? 'Switch to English' : '切换到中文');
    document.title = language === 'zh' ? 'Vault — 连接，由你掌控。' : 'Vault — Your network. Your rules.';
    document.querySelector('meta[name="description"]').content = language === 'zh'
      ? 'Vault 是开源、跨平台、自托管的 VPN，以共享 Rust 核心连接 Apple、Android 与 Linux。'
      : 'Vault is an open-source, cross-platform, self-hosted VPN connecting Apple, Android and Linux with one Rust core.';
  }
  button.addEventListener('click', () => {
    language = language === 'zh' ? 'en' : 'zh';
    try { localStorage.setItem('vault-language', language); } catch {}
    render();
  });
  document.querySelectorAll('[data-linux-arch]').forEach(archButton => {
    archButton.addEventListener('click', () => {
      selectedLinuxArch = archButton.dataset.linuxArch;
      updateLinuxDialog();
      renderRelease();
      linuxDialog.showModal();
    });
  });
  linuxDialogClose.addEventListener('click', () => linuxDialog.close());
  linuxDialog.addEventListener('click', event => {
    if (event.target !== linuxDialog) return;
    const bounds = linuxDialog.getBoundingClientRect();
    if (event.clientX < bounds.left || event.clientX > bounds.right || event.clientY < bounds.top || event.clientY > bounds.bottom) {
      linuxDialog.close();
    }
  });
  copy.addEventListener('click', async () => {
    const command = 'git clone https://github.com/DigholeNet/vault.git';
    try {
      if (!navigator.clipboard) throw new Error('Clipboard unavailable');
      await navigator.clipboard.writeText(command);
      copy.textContent = language === 'zh' ? '已复制 ✓' : 'Copied ✓';
      status.textContent = copy.textContent;
    } catch {
      const range = document.createRange();
      range.selectNodeContents(document.querySelector('.clone code'));
      const selection = window.getSelection();
      selection.removeAllRanges(); selection.addRange(range);
      copy.textContent = language === 'zh' ? '请手动复制' : 'Copy selected text';
      status.textContent = copy.textContent;
    }
    setTimeout(() => { copy.textContent = copy.dataset[language]; }, 2400);
  });
  const navigation = [...document.querySelectorAll('header nav a[href^="#"]')];
  const chapters = navigation.map(link => document.querySelector(link.getAttribute('href'))).filter(Boolean);
  function highlight(id) {
    navigation.forEach(link => {
      const active = link.getAttribute('href') === '#' + id;
      link.classList.toggle('active', active);
      if (active) link.setAttribute('aria-current', 'location');
      else link.removeAttribute('aria-current');
    });
  }
  let framePending = false;
  let clickedChapter = null;
  let releaseTimer;
  function updateNavigation() {
    if (clickedChapter) return;
    const boundary = document.querySelector('header').getBoundingClientRect().bottom + 60;
    let current = chapters[0];
    for (const chapter of chapters) {
      if (chapter.getBoundingClientRect().top <= boundary) current = chapter;
    }
    if (current) highlight(current.id);
  }
  navigation.forEach(link => link.addEventListener('click', () => {
    clickedChapter = link.getAttribute('href').slice(1);
    highlight(clickedChapter);
    clearTimeout(releaseTimer);
    releaseTimer = setTimeout(() => { clickedChapter = null; updateNavigation(); }, 1000);
  }));
  window.addEventListener('scroll', () => {
    if (framePending) return;
    framePending = true;
    requestAnimationFrame(() => { framePending = false; updateNavigation(); });
  }, { passive: true });
  window.addEventListener('resize', updateNavigation);
  window.addEventListener('hashchange', () => {
    if (!clickedChapter) updateNavigation();
  });
  render();
  updateNavigation();
})();
