// 한국어가 기본이라 HTML에 그대로 쓰고, ?lang=en일 때만 아래 문구로 바꿉니다.
const EN = {
  title: 'Catchup — a screenshot companion for Windows',
  description: 'A Windows tray app that lets you paste new screenshots right away and find old ones by their text.',
  skip: 'Skip to content', navAria: 'Menu', langAria: 'Language',
  navFeatures: 'Features', navKeys: 'Shortcuts', navInstall: 'Install', navFaq: 'FAQ',
  heroTitle: 'Paste new screenshots right away,<br>find old ones by their text',
  heroLede: 'A small popup shows up when you capture, ready to drag anywhere. Older screenshots are searchable by the words inside them.',
  download: 'Download',
  heroMeta: 'Windows 10 (22H2+) · Windows 11 · x64 · Free and open source',
  heroAlt: 'The gallery and the new-screenshot popup',
  searchTitle: 'Search by text',
  searchBody: 'Catchup reads the text in your screenshots with OCR. Type a word you remember and the screen shows up. Korean, English, Japanese and Chinese are supported.',
  searchHint: 'Open the gallery',
  searchAlt: 'Searching for a payment receipt in the dark-mode gallery',
  editTitle: 'Quick markup',
  editBody: 'Pen, highlighter, arrows, rectangles, number stamps, mosaic, crop and cutting out the middle. You can also drag over text in the image to copy it. Saving creates a new PNG and leaves the original alone.',
  editAlt: 'The editor with a rectangle and an arrow pointing at a receipt number',
  settingsTitle: 'Fits the way you work',
  settingsBody: 'Pick the folders to watch and how to sort them by date. Optionally save copied images or convert to lossless WebP — both are off by default.',
  settingsAlt: 'Image settings: WebP conversion and clipboard saving',
  dragTitle: 'Drag it straight in',
  dragBody: 'Drop a screenshot from the popup or the gallery right into a chat or document.',
  clipTitle: 'Keep copied images',
  clipBody: 'When enabled, images on the clipboard are saved as PNG. Duplicates of saved captures are skipped.',
  tidyTitle: 'Sorted by date',
  tidyBody: 'New screenshots go into date folders, and existing ones can be sorted in one go.',
  localTitle: 'Stays on your PC',
  localBody: 'OCR and editing run locally. The only network use is checking for updates.',
  keysTitle: 'Works from the keyboard',
  keysLede: 'Open the gallery, search and paste without touching the mouse.',
  keyOpen: 'Open or close the gallery (configurable)', keyTypeKey: 'Type', keyType: 'Search with OCR',
  keyMove: 'Move between cards', keyEnter: 'Copy as PNG and close', keyReveal: 'Show in File Explorer',
  keySpace: 'Open the viewer and editor', keyEsc: 'Clear the search, press again to close',
  installTitle: 'Install',
  installLede: 'Windows 10 (22H2+) or Windows 11, x64. No administrator rights needed.',
  step1: 'Download <code>*-setup.exe</code> from <a href="https://github.com/jinhoOps/catchup-shot/releases/latest">Releases</a> and run it.',
  step2: 'Check the watched folders and WebP option in the first-run guide.',
  step3: 'Click the tray icon or press <kbd>Alt</kbd> + <kbd>Shift</kbd> + <kbd>A</kbd> to open the gallery.',
  smartscreen: 'If SmartScreen warns you, choose <b>More info → Run anyway</b>. WebView2 is installed along the way if it is missing.',
  faqTitle: 'FAQ',
  q1: 'Are my screenshots sent anywhere?',
  a1: 'No. OCR and editing happen on your PC and images are never uploaded. The network is used only to check for updates.',
  q2: 'Does it change or delete my files?',
  a2: 'Edits are saved as new PNGs. Only if you turn on WebP conversion is the original PNG moved to the Recycle Bin, after a pixel-by-pixel check.',
  q3: 'Which folders does it watch?',
  a3: 'The Windows screenshots folder (Pictures\\Screenshots) by default. You can add more in Settings.',
  q4: 'Japanese or Chinese text is not found.',
  a4: 'Windows needs the OCR language pack. You can install it from Settings → Search.',
  releases: 'Releases', issues: 'Feedback & issues'
};

(() => {
  const lang = new URLSearchParams(location.search).get('lang') === 'en' ? 'en' : 'ko';
  document.querySelectorAll('[data-lang]').forEach((a) => {
    if (a.dataset.lang === lang) a.setAttribute('aria-current', 'true');
  });

  if (lang === 'en') {
    document.documentElement.lang = 'en';
    document.title = EN.title;
    document.querySelector('meta[name="description"]').content = EN.description;
    document.querySelectorAll('[data-i18n]').forEach((el) => {
      const text = EN[el.dataset.i18n];
      if (text) el.innerHTML = text;
    });
    document.querySelectorAll('[data-i18n-alt]').forEach((el) => { el.alt = EN[el.dataset.i18nAlt]; });
    document.querySelectorAll('[data-i18n-aria]').forEach((el) => {
      el.setAttribute('aria-label', EN[el.dataset.i18nAria]);
    });
  }

  // 최신 릴리스의 설치 파일로 바로 연결합니다. 실패하면 Releases 페이지 링크를 그대로 둡니다.
  fetch('https://api.github.com/repos/jinhoOps/catchup-shot/releases/latest', {
    headers: { Accept: 'application/vnd.github+json' }
  })
    .then((r) => (r.ok ? r.json() : Promise.reject(new Error(String(r.status)))))
    .then((release) => {
      const installer = release.assets?.find((a) => /-setup\.exe$/i.test(a.name));
      document.querySelectorAll('.js-version').forEach((el) => { el.textContent = release.tag_name; });
      if (installer) {
        document.querySelectorAll('.js-download').forEach((a) => { a.href = installer.browser_download_url; });
      }
    })
    .catch(() => {});
})();
