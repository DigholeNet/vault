window.vaultSite = (() => {
  const header = document.querySelector('.site-header');
  const inUi = document.body.hasAttribute('data-ui');
  const home = inUi ? '../index.html' : '';
  const prototype = inUi ? 'index.html' : 'ui/index.html';
  header.insertAdjacentHTML('beforeend', `
    <nav id="site-nav" aria-label="Main navigation" data-label-zh="main_navigation" data-label-en="Main navigation">
      <a href="${home}#downloads"><svg class="nav-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3v12m-4-4 4 4 4-4M4 16v4h16v-4"/></svg><span data-zh="downloads" data-en="Downloads">Downloads</span></a>
      <a href="${home}#start"><svg class="nav-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="9"/><path d="m10 8 6 4-6 4V8Z"/></svg><span data-zh="get_started" data-en="Get started">Get started</span></a>
      <a href="${prototype}" data-section="ui"><svg class="nav-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M3 9h18M9 9v11"/></svg>UI</a>
      <a href="${home}#architecture"><svg class="nav-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m12 3 9 5-9 5-9-5 9-5Z"/><path d="m3 12 9 5 9-5M3 16l9 5 9-5"/></svg><span data-zh="architecture" data-en="Architecture">Architecture</span></a>
      <a href="${home}#developers"><svg class="nav-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m7 7-5 5 5 5m10-10 5 5-5 5M14 4l-4 16"/></svg><span data-zh="developers" data-en="Developers">Developers</span></a>
      <a href="${home}#faq"><svg class="nav-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="9"/><path d="M9.5 9a2.5 2.5 0 0 1 5 .5c0 1.5-2.5 2-2.5 3.5"/><path d="M12 16.5h.01" stroke-width="2.5"/></svg><span data-zh="faq" data-en="FAQ">FAQ</span></a>
    </nav>
    <div class="header-actions">
      <button id="menu-toggle" aria-controls="site-nav" aria-expanded="false" aria-label="Menu" data-label-zh="site_menu" data-label-en="Menu"><svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M3 6h18M3 12h18M3 18h18"/></svg></button>
      <button id="theme-toggle" type="button" aria-label="Switch to dark theme"><svg class="theme-moon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20.9 13.1A9 9 0 0 1 10.9 3a9 9 0 1 0 10 10.1Z"/></svg><svg class="theme-sun" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" aria-hidden="true"><circle cx="12" cy="12" r="4"/><path d="M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5"/></svg><span id="theme-label">Dark</span></button>
      <button id="language" aria-label="Switch to Chinese">ZH</button>
      <a class="github" href="https://github.com/DigholeNet/vault">GitHub ↗</a>
    </div>
`);
  const footer = document.querySelector('.site-footer');
  footer.prepend(header.querySelector('.brand').cloneNode(true));
  footer.insertAdjacentHTML('beforeend', `
    <p data-zh="built_with_rust_open_under_mit" data-en="Built with Rust. Open under MIT.">Built with Rust. Open under MIT.</p>
    <div><a href="https://github.com/DigholeNet/vault/blob/main/PRIVACY.md" data-zh="privacy" data-en="Privacy">Privacy</a><a href="https://github.com/DigholeNet/vault/blob/main/SECURITY.md" data-zh="security" data-en="Security">Security</a><a href="https://github.com/DigholeNet/vault/blob/main/LICENSE">MIT ↗</a></div>
  `);
  const menu = header.querySelector('#menu-toggle');
  const nav = header.querySelector('#site-nav');
  if (inUi) nav.querySelector('[data-section="ui"]').setAttribute('aria-current', 'location');

  function setMenu(open) {
    menu.setAttribute('aria-expanded', String(open));
    header.classList.toggle('menu-open', open);
  }
  menu.addEventListener('click', () => {
    const open = !header.classList.contains('menu-open');
    setMenu(open);
    if (open) nav.querySelector('a').focus();
  });
  document.addEventListener('click', event => {
    if (!menu.contains(event.target)) setMenu(false);
  });
  document.addEventListener('keydown', event => {
    if (event.key === 'Escape' && header.classList.contains('menu-open')) {
      setMenu(false);
      menu.focus();
    }
  });
  document.addEventListener('focusin', event => {
    if (!header.contains(event.target)) setMenu(false);
  });
  window.matchMedia('(max-width: 1100px)').addEventListener('change', () => setMenu(false));

  const zh = window.vaultChinese;
  if (zh) {
    for (const attr of ['data-zh', 'data-label-zh', 'data-available-zh']) {
      document.querySelectorAll('[' + attr + ']').forEach(element => {
        const key = element.getAttribute(attr);
        if (attr === 'data-zh' && !element.hasAttribute('data-en')) {
          element.dataset.en = element.textContent;
        }
        element.setAttribute(attr, zh[key] ?? element.getAttribute(attr.replace('zh', 'en')));
      });
    }
  }
  const button = document.getElementById('language');
  const themeButton = document.getElementById('theme-toggle');
  const themeLabel = document.getElementById('theme-label');
  function updateThemeControl() {
    const dark = window.vaultTheme?.get() === 'dark';
    themeLabel.textContent = language === 'zh' ? (dark ? zh.light : zh.dark) : (dark ? 'Light' : 'Dark');
    const label = language === 'zh'
      ? (dark ? zh.switch_light : zh.switch_dark)
      : (dark ? 'Switch to light theme' : 'Switch to dark theme');
    themeButton.setAttribute('aria-label', label);
    themeButton.title = label;
  }
  themeButton.addEventListener('click', () => {
    window.vaultTheme.set(window.vaultTheme.get() === 'dark' ? 'light' : 'dark');
  });
  window.addEventListener('vault-theme-change', updateThemeControl);
  let language = 'en';
  try { language = localStorage.getItem('vault-language') || (navigator.language.startsWith('zh') ? 'zh' : 'en'); } catch {}
  if (!['zh', 'en'].includes(language)) language = 'zh';
  if (!zh) {
    language = 'en';
    button.hidden = true;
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
    button.textContent = language === 'zh' ? 'EN' : zh?.chinese;
    button.setAttribute('aria-label', language === 'zh' ? 'Switch to English' : (zh?.switch_chinese || 'Switch to Chinese'));
  }
  button.addEventListener('click', () => {
    language = language === 'zh' ? 'en' : 'zh';
    try { localStorage.setItem('vault-language', language); } catch {}
    render();
    window.dispatchEvent(new Event('vault-language-change'));
  });
  render();
  return { zh, get language() { return language; } };
})();
