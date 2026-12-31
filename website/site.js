window.vaultSite = (() => {
  const header = document.querySelector('.site-header');
  const inUi = document.body.hasAttribute('data-ui');
  const inDocs = document.body.hasAttribute('data-docs');
  const home = inDocs || inUi ? header.querySelector('.brand').getAttribute('href') : '';
  const root = home.replace(/index\.html$/, '');
  header.insertAdjacentHTML('beforeend', `
    <nav id="site-nav" aria-label="Main navigation" data-label-zh="main_navigation" data-label-en="Main navigation">
      <a href="${home}#start" data-section="start"><svg class="nav-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0ZM10 8l6 4-6 4Z"/></svg><span data-zh="get_started">Get started</span></a>
      <a href="${root}preview.html" data-section="ui"><svg class="nav-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M3 9h18M9 9v11"/></svg><span data-zh="nav_preview">Preview</span></a>
      <a href="${root}docs.html" data-section="docs"><svg class="nav-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round" aria-hidden="true"><path d="M12 6Q7 3 2 5v15q5-2 10 1 5-3 10-1V5q-5-2-10 1v15"/></svg><span data-zh="docs">Docs</span></a>
    </nav>
    <div class="header-actions">
      <button id="menu-toggle" aria-controls="site-nav" aria-expanded="false" aria-label="Menu" data-label-zh="site_menu" data-label-en="Menu"><svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M3 6h18M3 12h18M3 18h18"/></svg></button>
      <button id="theme-toggle" type="button" aria-label="Switch to dark theme"><svg class="theme-moon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20.9 13.1A9 9 0 0 1 10.9 3a9 9 0 1 0 10 10.1Z"/></svg><svg class="theme-sun" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" aria-hidden="true"><circle cx="12" cy="12" r="4"/><path d="M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5"/></svg></button>
      <button id="language" aria-label="Switch to Chinese">ZH</button>
      <a class="github" href="https://github.com/DigholeNet/vault">GitHub<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 13 13 3M4 3h9v9"/></svg></a>
      <a class="nav-download" href="${home}#downloads"><svg class="nav-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3v12m-4-4 4 4 4-4M4 16v4h16v-4"/></svg><span data-zh="nav_download">Download</span></a>
    </div>
`);
  const footer = document.querySelector('.site-footer');
  footer.prepend(header.querySelector('.brand').cloneNode(true));
  footer.insertAdjacentHTML('beforeend', `
    <p data-zh="built_with_rust_open_under_mit" data-en="Built with Rust. Open under MIT.">Built with Rust. Open under MIT.</p>
    <div><a href="${home}#faq" data-zh="faq">FAQ</a><a href="https://github.com/DigholeNet/vault/blob/main/PRIVACY.md" data-zh="privacy" data-en="Privacy">Privacy</a><a href="https://github.com/DigholeNet/vault/blob/main/SECURITY.md" data-zh="security" data-en="Security">Security</a><a href="https://github.com/DigholeNet/vault/blob/main/LICENSE">MIT</a></div>
  `);
  const menu = header.querySelector('#menu-toggle');
  const nav = header.querySelector('#site-nav');
  nav.append(header.querySelector('.github').cloneNode(true));
  if (inDocs) nav.querySelector('[data-section="docs"]').setAttribute('aria-current', 'location');
  if (inUi) nav.querySelector('[data-section="ui"]').setAttribute('aria-current', 'location');

  function setMenu(open) {
    menu.setAttribute('aria-expanded', String(open));
    header.classList.toggle('menu-open', open);
  }
  menu.addEventListener('click', event => {
    const open = !header.classList.contains('menu-open');
    setMenu(open);
    if (open && event.detail === 0) nav.querySelector('a').focus();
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
  window.matchMedia('(max-width: 860px)').addEventListener('change', () => setMenu(false));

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
  function updateThemeControl() {
    const dark = window.vaultTheme?.get() === 'dark';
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
  const description = document.querySelector('meta[name="description"]');
  const englishDescription = description.content;
  function render() {
    description.content = language === 'zh' ? zh[description.dataset.descriptionZh] : englishDescription;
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
