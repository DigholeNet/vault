(() => {
  if (document.body.dataset.docs === 'index' &&
      ['#before-you-start', '#set-up-a-client', '#connect-and-verify'].includes(location.hash)) {
    location.replace('docs/quick-start.html' + location.search + location.hash);
    return;
  }
  const groups = [
    ["Getting started", [
      ["index", "Overview", "Documentation"],
      ["quick-start", "First connection", "VPN Get started"],
      ["installation", "Install and upgrade", "System requirements upgrade packages"],
    ]],
    ["Clients", [
      ["android", "Android", "APK Keystore"],
      ["ios", "iOS", "Xcode"],
      ["macos", "macOS", "Dock"],
      ["windows", "Windows", "Windows 11 x64 VaultService Wintun PowerShell WinUI"],
      ["linux", "Linux Edge", "edge.toml systemd DNS P2P rp_filter network recovery"],
    ]],
    ["Server", [
      ["supernode", "Deploy and configure Supernode", "Linux supernode.toml UDP systemd service configuration password port iface IPv4 IPv6"],
      ["networking", "Network and forwarding", "iptables NAT IPv6 sysctl"],
    ]],
    ["Operations", [
      ["profiles", "Manage profiles", "DNS MTU Keychain Keystore Android iOS macOS"],
      ["diagnostics", "Connection diagnostics", "DNS HTTPS ICMP"],
      ["troubleshooting", "Troubleshooting", "VPN DNS"],
      ["performance", "Performance and tuning", "MTU CPU iperf3"],
    ]],
    ["How Vault works", [
      ["architecture", "Architecture", "P2P UDP relay peers"],
      ["protocol", "Wire protocol", "UDP SPAKE2 handshake AEAD"],
      ["routing", "Routing and protection", "DNS"],
    ]],
    ["Developers", [
      ["structure", "Project structure", ""],
      ["building", "Build from source", "Xcode Gradle Rust APK"],
      ["bridge", "Client bindings", "UniFFI diagnostic engine IPC"],
      ["testing", "Testing and contributing", "cargo fuzz pull request contribution verification"],
      ["releasing", "Packaging and releases", "CI signing APK"],
    ]],
  ];
  const site = window.vaultSite;
  const slug = document.body.dataset.docs;
  function pageHref(id) {
    if (id === 'index') return slug === 'index' ? 'docs.html' : '../docs.html';
    return (slug === 'index' ? 'docs/' : '') + id + '.html';
  }
  const pages = groups.flatMap(([, items]) => items);
  const current = pages.findIndex(([id]) => id === slug);
  const text = (key, english) => site.language === 'zh' ? site.zh[key] ?? english : english;
  const title = ([id, en]) => text('doc_' + id, en);
  const aside = document.querySelector('aside');
  aside.innerHTML = '<nav id="list" class="doc-list"></nav>';
  const list = aside.querySelector('nav');
  const outline = document.querySelector('#outline');
  const toc = document.querySelector('#toc');
  const tools = document.querySelector('.article-tools');
  const summary = outline.querySelector('summary');
  const icon = '<svg aria-hidden="true" width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="10" cy="10" r="7"/><path d="m15 15 6 6"/></svg>';
  tools.insertAdjacentHTML('afterbegin', '<button id="toggle" aria-haspopup="dialog"></button>');
  outline.insertAdjacentHTML('beforebegin', `<button id="find-doc" aria-haspopup="dialog" aria-keyshortcuts="/">${icon}</button>`);
  const toggle = tools.querySelector('#toggle');
  const find = tools.querySelector('#find-doc');
  const dialog = document.createElement('dialog');
  dialog.id = 'doc-search';
  dialog.innerHTML = `
    <div class="search">${icon}<input type="search" autofocus><button type="button">×</button></div>
    <nav class="doc-list"></nav>`;
  document.body.append(dialog);
  const search = dialog.querySelector('input');
  const resultsList = dialog.querySelector('nav');
  const close = dialog.querySelector('button');
  const headings = [...document.querySelectorAll('article :is(h2,h3)')];
  outline.hidden = !headings.length;
  toc.addEventListener('click', event => {
    const link = event.target.closest('a');
    if (!link) return;
    outline.open = false;
    const heading = document.getElementById(link.hash.slice(1));
    heading.tabIndex = -1;
    heading.focus({ preventScroll: true });
  });
  function dismissOutline(event) {
    if (!outline.contains(event.target)) outline.open = false;
  }
  document.addEventListener('click', dismissOutline);
  document.addEventListener('focusin', dismissOutline);
  outline.addEventListener('keydown', event => {
    if (event.key === 'Escape') {
      outline.open = false;
      summary.focus();
    }
  });
  outline.addEventListener('toggle', () => {
    if (!outline.open) return;
    highlight();
    const active = toc.querySelector('.current');
    if (active) toc.scrollTop = active.offsetTop - toc.clientHeight / 2;
  });
  const collapsed = new Set();
  function element(parent, tag, label, href) {
    const node = document.createElement(tag);
    node.textContent = label;
    if (href) node.href = href;
    parent.append(node);
    return node;
  }

  function renderList(target, query = '') {
    target.replaceChildren();
    groups.forEach(([group, items], index) => {
      const label = text('doc_group_' + index, group);
      const results = items.filter(([id, en, tags]) =>
        [group, label, id, en, tags, site.zh?.['doc_' + id], site.zh?.['doc_search_' + id]].join(' ').toLowerCase().includes(query));
      if (!results.length) return;
      const section = element(target, 'details', '');
      section.open = target !== list || !collapsed.has(group);
      element(section, 'summary', label);
      section.addEventListener('toggle', () => {
        if (target === list && section.isConnected) {
          if (section.open) collapsed.delete(group);
          else collapsed.add(group);
        }
      });
      for (const item of results) {
        const link = element(section, 'a', title(item), pageHref(item[0]));
        if (item[0] === slug) {
          link.className = 'active';
          link.setAttribute('aria-current', 'page');
        }
      }
    });
    if (!target.children.length) element(target, 'p', text('doc_empty', 'No documents found')).className = 'empty';
  }
  function showSearch(browse = false) {
    outline.open = false;
    search.value = '';
    renderList(resultsList);
    // Opening the mobile menu should not bring up the keyboard.
    search.autofocus = !browse;
    close.autofocus = browse;
    dialog.showModal();
    resultsList.scrollTop = 0;
  }
  find.addEventListener('click', () => showSearch());
  toggle.addEventListener('click', () => showSearch(true));
  close.addEventListener('click', () => dialog.close());
  dialog.addEventListener('click', event => {
    if (event.target === dialog) dialog.close();
  });
  search.addEventListener('input', () => {
    renderList(resultsList, search.value.trim().toLowerCase());
    resultsList.scrollTop = 0;
  });
  search.addEventListener('keydown', event => {
    if (event.isComposing) return;
    if (event.key === 'Enter') resultsList.querySelector('a')?.click();
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      resultsList.querySelector('a')?.focus();
    }
  });
  document.addEventListener('keydown', event => {
    if (event.key === '/' && !event.ctrlKey && !event.metaKey && !event.altKey && event.target !== search) {
      event.preventDefault();
      if (dialog.open) search.focus();
      else showSearch();
    }
  });

  function copyButton(parent, value, key, label) {
    const button = element(parent, 'button', '');
    button.setAttribute('aria-live', 'polite');
    const reset = () => { button.textContent = text(key, label); };
    reset();
    button.addEventListener('click', async () => {
      try {
        await navigator.clipboard.writeText(value());
        button.textContent = text('doc_copied', 'Copied');
      } catch {
        window.prompt(text('doc_manual', 'Copy manually'), value());
      }
      setTimeout(reset, 1800);
    });
    return reset;
  }
  const codeLabels = [...document.querySelectorAll('pre')].map(pre => {
    const box = document.createElement('div');
    box.className = 'code';
    pre.replaceWith(box);
    const bar = element(box, 'div', pre.querySelector('code').className.replace('language-', '') || 'Text');
    box.append(pre);
    return copyButton(bar, () => pre.textContent, 'doc_copy', 'Copy');
  });

  // Keep links and inline code in the HTML. Translations can reorder them by index.
  const paragraphs = [...document.querySelectorAll('[data-rich-zh]')].map(node => {
    const original = [...node.childNodes];
    const inline = [...node.children];
    return () => {
      const value = text(node.dataset.richZh, '');
      if (!value) return node.replaceChildren(...original);
      node.replaceChildren();
      for (const part of value.split(/(\{\d+(?::[^}]*)?\})/)) {
        const match = part.match(/^\{(\d+)(?::([^}]*))?\}$/);
        if (!match) node.append(part);
        else {
          const child = inline[match[1]].cloneNode(true);
          if (match[2]) child.textContent = match[2];
          node.append(child);
        }
      }
    };
  });

  let anchors = [];
  function highlight() {
    const top = tools.getBoundingClientRect().bottom + 20;
    let active = 0;
    headings.forEach((heading, i) => { if (heading.getBoundingClientRect().top <= top) active = i; });
    // Near the footer, a short final section cannot reach the header.
    if (window.scrollY + window.innerHeight >= document.documentElement.scrollHeight - 2) {
      const target = headings.findIndex(h => '#' + h.id === location.hash && h.getBoundingClientRect().top >= top - 8);
      active = target >= 0 ? target : headings.length - 1;
    }
    if (!anchors[active] || anchors[active].classList.contains('current')) return;
    anchors.forEach((link, i) => link.classList.toggle('current', i === active));
    if (!outline.open) return;
    const link = anchors[active];
    if (link.offsetTop < toc.scrollTop || link.offsetTop + link.offsetHeight > toc.scrollTop + toc.clientHeight) {
      toc.scrollTop = link.offsetTop - toc.clientHeight / 2;
    }
  }
  function render() {
    paragraphs.forEach(update => update());
    codeLabels.forEach(update => update());
    const docs = text('docs', 'Docs');
    document.title = title(pages[current]) + ' · Vault ' + docs;
    toggle.textContent = '☰  ' + text('doc_menu', 'Menu');
    search.placeholder = text('doc_search', 'Search docs');
    search.setAttribute('aria-label', search.placeholder);
    list.setAttribute('aria-label', docs);
    find.title = search.placeholder + ' (/)';
    find.setAttribute('aria-label', search.placeholder);
    dialog.setAttribute('aria-label', search.placeholder);
    close.setAttribute('aria-label', text('close', 'Close'));
    renderList(list);
    const selected = list.querySelector('.active');
    if (selected && aside.scrollHeight > aside.clientHeight) {
      aside.scrollTop = selected.offsetTop - aside.clientHeight / 2;
    }
    const group = groups.findIndex(([, items]) => items.includes(pages[current]));
    const crumb = document.querySelector('#crumb');
    crumb.replaceChildren();
    element(crumb, 'a', docs, pageHref('index'));
    crumb.append(' / ' + text('doc_group_' + group, groups[group][0]));
    const next = document.querySelector('#next');
    next.replaceChildren();
    const prevPage = pages[current - 1], nextPage = pages[current + 1];
    if (prevPage) element(next, 'a', '← ' + text('doc_prev', 'Previous') + ' · ' + title(prevPage), pageHref(prevPage[0]));
    if (nextPage) element(next, 'a', text('doc_next', 'Next') + ' · ' + title(nextPage) + ' →', pageHref(nextPage[0]));
    toc.replaceChildren();
    anchors = headings.map(heading => {
      const link = element(toc, 'a', heading.textContent, '#' + heading.id);
      if (heading.tagName === 'H3') link.className = 'sub';
      return link;
    });
    copyButton(element(toc, 'div', ''), () => location.href, 'doc_link', 'Copy link');
    highlight();
  }
  window.addEventListener('hashchange', highlight);
  window.addEventListener('resize', highlight);
  window.addEventListener('scroll', highlight, { passive:true });
  window.addEventListener('vault-language-change', render);
  render();
})();
