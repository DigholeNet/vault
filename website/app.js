(() => {
  const site = window.vaultSite;
  const { zh } = site;
  let language = site.language;
  const copy = document.getElementById('copy');
  const status = document.getElementById('copy-status');
  const diagram = document.querySelector('.architecture-detail');
  const smallScreen = window.matchMedia('(max-width: 760px)');
  function sizeDiagram() {
    diagram.open = !smallScreen.matches;
  }
  sizeDiagram();
  smallScreen.addEventListener('change', sizeDiagram);

  // Only highlight a likely platform. Package availability still comes from the release snapshot.
  const ua = navigator.userAgent;
  const platform = /Android/i.test(ua) ? 'Android'
    : /iPhone|iPad|iPod/.test(ua) || (/Macintosh/.test(ua) && navigator.maxTouchPoints > 1) ? 'iOS'
    : /Macintosh/.test(ua) ? 'macOS' : /Linux/.test(ua) ? 'Linux' : null;
  const heading = document.querySelector(`[data-platform="${platform}"]`);
  if (heading) {
    const badge = document.createElement('small');
    badge.className = 'platform-badge';
    badge.dataset.zh = zh?.current_platform ?? 'Your platform';
    badge.dataset.en = 'Your platform';
    badge.textContent = badge.dataset[language];
    heading.append(badge);
  }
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
    const archLabel = selectedLinuxArch.toUpperCase();
    linuxDialogTitle.textContent = `Edge · ${archLabel}`;
    linuxDialogClose.setAttribute('aria-label', language === 'zh' ? zh.close_download : 'Close download dialog');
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
        ? zh.only_arch.replace('{arch}', arches[0])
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
      const platform = component === 'edge' ? 'Edge' : (language === 'zh' ? zh.linux_server : 'Linux server');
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
        button.querySelector('span').textContent = (language === 'zh' ? zh.download : 'Download ') + arch;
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
        ? zh.published + release.published
        : 'Stable release · ' + release.published;
    }
    const labels = language === 'zh'
      ? { android: zh.download_apk, macos: zh.download_mac }
      : { android: 'Download APK', macos: 'Download macOS ZIP' };
    const formatLabels = { deb: 'DEB', rpm: 'RPM', binary: language === 'zh' ? zh.binary : 'Binary (.tar.gz)' };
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
        const fallback = language === 'zh' ? zh.releases : 'View releases';
        label.textContent = asset ? (formatLabels[link.dataset.linuxFormat] || labels[key] || fallback) : fallback;
      }
    });
    renderLinuxPackages(release);
    document.getElementById('release-notes').href = release.url;
    if (release.version) {
      document.getElementById('release-status').textContent = release.version + ' · ' + release.published;
      document.getElementById('release-description').textContent = language === 'zh'
        ? zh.release_info
        : 'These links come from the latest stable release. If an asset is unavailable for your platform, check release notes or build from source.';
    }
    const qr = document.querySelector('.android-qr-link');
    const qrAction = release.assets.android ? labels.android : (language === 'zh' ? zh.android_releases : 'View Android releases');
    qr.setAttribute('aria-label', qrAction);
    qr.querySelector('img').alt = qrAction + (language === 'zh' ? zh.qr_code : ' QR code');
    document.getElementById('android-qr-caption').textContent = release.assets.android
      ? (language === 'zh' ? zh.scan_apk : 'Scan to download the same APK')
      : (language === 'zh' ? zh.scan_releases : 'Scan to view releases');
  }
  function render() {
    language = site.language;
    updateLinuxDialog();
    renderRelease();
    document.title = language === 'zh' ? zh.title : 'Vault — Your network. Your rules.';
    document.querySelector('meta[name="description"]').content = language === 'zh'
      ? zh.description
      : 'Vault is an open-source, cross-platform, self-hosted VPN connecting Apple, Android and Linux with one Rust core.';
  }
  window.addEventListener('vault-language-change', () => {
    render();
    syncHeader();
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
    const command = document.querySelector('.clone code').textContent;
    try {
      if (!navigator.clipboard) throw new Error('Clipboard unavailable');
      await navigator.clipboard.writeText(command);
      copy.textContent = language === 'zh' ? zh.copied : 'Copied ✓';
      status.textContent = copy.textContent;
    } catch {
      const range = document.createRange();
      range.selectNodeContents(document.querySelector('.clone code'));
      const selection = window.getSelection();
      selection.removeAllRanges(); selection.addRange(range);
      copy.textContent = language === 'zh' ? zh.manual_copy : 'Copy selected text';
      status.textContent = copy.textContent;
    }
    setTimeout(() => { copy.textContent = copy.dataset[language]; }, 2400);
  });
  // UI opens the prototype, but its homepage preview also participates in scroll tracking.
  const navigation = [...document.querySelectorAll('#site-nav a')];
  const chapters = navigation.map(link => document.getElementById(link.dataset.section || link.hash.slice(1)));
  function highlight(id) {
    navigation.forEach((link, index) => {
      const active = chapters[index].id === id;
      link.classList.toggle('active', active);
      if (active) link.setAttribute('aria-current', 'location');
      else link.removeAttribute('aria-current');
    });
  }
  let framePending = false;
  const header = document.querySelector('header');
  function updateNavigation() {
    const boundary = header.getBoundingClientRect().bottom + 2;
    let current = null;
    for (const chapter of chapters) {
      if (chapter.getBoundingClientRect().top > boundary) break;
      current = chapter;
    }
    highlight(current?.id);
  }
  function syncHeader() {
    document.documentElement.style.setProperty('--header-height', header.offsetHeight + 'px');
    updateNavigation();
  }
  window.addEventListener('scroll', () => {
    if (framePending) return;
    framePending = true;
    requestAnimationFrame(() => { framePending = false; updateNavigation(); });
  }, { passive: true });
  render();
  syncHeader();
  new ResizeObserver(syncHeader).observe(header);
  window.addEventListener('resize', syncHeader);
  window.addEventListener('hashchange', updateNavigation);
})();
