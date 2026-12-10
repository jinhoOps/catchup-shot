(() => {
  const supported = ['ko', 'en'];
  const params = new URLSearchParams(location.search);
  const fromQuery = params.get('lang');
  const language = supported.includes(fromQuery) ? fromQuery : 'ko';
  const copy = window.CATCHUP_COPY[language];
  const releasesUrl = 'https://github.com/jinhoOps/catchup-shot/releases/latest';

  document.documentElement.lang = language;
  document.title = copy.title;
  document.querySelector('meta[name="description"]').content = copy.description;
  document.querySelectorAll('[data-i18n]').forEach((element) => {
    const value = copy[element.dataset.i18n];
    if (value) element.innerHTML = value;
  });
  document.querySelectorAll('[data-i18n-alt]').forEach((image) => {
    image.alt = copy[image.dataset.i18nAlt];
  });
  document.querySelectorAll('[data-i18n-aria]').forEach((element) => {
    element.setAttribute('aria-label', copy[element.dataset.i18nAria]);
  });
  document.querySelectorAll('[data-lang]').forEach((button) => {
    const selected = button.dataset.lang === language;
    button.setAttribute('aria-pressed', String(selected));
    button.addEventListener('click', () => {
      const next = new URL(location.href);
      next.searchParams.set('lang', button.dataset.lang);
      location.assign(next);
    });
  });

  const faqList = document.querySelector('#faq-list');
  copy.faqs.forEach(([question, answer]) => {
    const details = document.createElement('details');
    const summary = document.createElement('summary');
    const response = document.createElement('p');
    summary.textContent = question;
    response.textContent = answer;
    details.append(summary, response);
    faqList.append(details);
  });

  const download = document.querySelector('#download-button');
  download.href = releasesUrl;
  fetch('https://api.github.com/repos/jinhoOps/catchup-shot/releases/latest', {
    headers: { Accept: 'application/vnd.github+json' }
  }).then((response) => {
    if (!response.ok) throw new Error('Release unavailable');
    return response.json();
  }).then((release) => {
    const version = release.tag_name;
    const installer = release.assets?.find((asset) => /-setup\.exe$/i.test(asset.name));
    const versionLine = document.querySelector('#version-line');
    versionLine.textContent = copy.latestVersion.replace('{version}', version);
    if (installer) {
      download.href = installer.browser_download_url;
      download.setAttribute('aria-label', copy.directDownload.replace('{version}', version));
    }
  }).catch(() => {
    document.querySelector('#version-line').textContent = copy.versionFallback;
  });
})();
