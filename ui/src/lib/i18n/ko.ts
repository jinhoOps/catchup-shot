// UI 문자열. 말투는 DESIGN.md §2를 따르고, 토마토 말장난은 화면당 한 번만 씁니다.

export const ko = {
  appName: "Catchup",
  today: "오늘",
  yesterday: "어제",
  freshToday: (n: number) => `새로 딴 스크린샷 ${n}`,
  emptyTitle: "아직 딴 스크린샷이 없어요.",
  emptyHint: "Win + Shift + S로 하나 찍어 보세요",
  /** `index:progress` = OCR 진행률 (DESIGN.md §2 "OCR 진행") */
  ocrProgress: (done: number, total: number) => `글자 읽는 중 ${done}/${total}`,
  ocrProgressLabel: "글자 읽기 진행률",
  loadFailed: "목록을 불러오지 못했어요",
  thumbLoading: "썸네일 준비 중",
  shotList: "스크린샷 목록",
  shotLabel: (fileName: string, time: string, size: string) =>
    [fileName, time, size].filter(Boolean).join(", "),
  copyButton: "PNG로 복사",
  copied: "쏙! PNG로 복사했어요",
  commandFailed: "작업을 끝내지 못했어요",
  // 푸터 단축키 힌트 (DESIGN.md §6-1)
  hintCopy: "PNG 복사",
  hintReveal: "폴더에서 보기",
  hintDrag: "끌어서 바로 붙여넣기",
  openSettings: "설정",

  // 검색 (DESIGN.md §6-2, §7)
  search: {
    label: "스크린샷 검색",
    placeholder: "스크린샷 속 글자까지 찾아보세요",
    clear: "검색어 지우기",
    results: "검색 결과",
    /** "**결제 완료**가 보이는 스크린샷 4개"에서 굵은 검색어 뒤에 붙는 부분. 조사는 받침에 따라 이/가. */
    countTail: (particle: string, n: number) => `${particle} 보이는 스크린샷 ${n}개`,
    /** DESIGN.md §2 "검색 결과 없음" */
    empty: (query: string, particle: string) => `'${query}'${particle} 보이는 스크린샷이 없어요`,
    failed: "검색하지 못했어요",
    hintClear: "검색 지우기",
  },

  // 설정 창 (DESIGN.md §6-4)
  settings: {
    title: "설정",
    close: "닫기",
    loadFailed: "설정을 불러오지 못했어요",
    saveFailed: "설정을 저장하지 못했어요",
    foldersTitle: "감시 폴더",
    foldersList: "감시 중인 폴더",
    watching: "감시 중",
    watchingDefault: "기본 · 감시 중",
    inaccessible: "접근할 수 없어요",
    addFolder: "폴더 추가",
    alreadyWatching: "이미 감시 중인 폴더예요",
    removeFolder: (path: string) => `${path} 감시 그만하기`,
    behaviorTitle: "동작",
    miniPopup: "새 스크린샷 미니 팝업",
    miniPopupCaption: "새로 찍으면 트레이 위에 바로 띄워요",
    launchAtLogin: "로그인할 때 실행",
    launchAtLoginCaption: "Windows에 로그인하면 트레이에서 기다려요",
    storagePowerTitle: "저장 공간과 전원",
    batterySaver: "배터리 절약",
    batterySaverCaption: "배터리로 쓸 때는 글자 읽기를 천천히, 절전 모드나 배터리 20% 미만이면 멈춰요",
    webp: "WebP로 저장 공간 줄이기",
    webpCaption: "화질 손실 없이 바꾸고 원본 PNG는 휴지통으로 보내요. 전원이 연결돼 있을 때만 바꿔요",
    webpConfirm: (n: number) =>
      n > 0
        ? `기존 PNG 스크린샷 ${n}장을 WebP로 바꾸고 원본은 휴지통으로 보내요`
        : "앞으로 찍는 PNG 스크린샷을 WebP로 바꾸고 원본은 휴지통으로 보내요",
    webpConfirmButton: "바꾸기",
    webpCancel: "취소",
    /** "12장 변환 · 3.4MB 절약 · 변환 대기 3장" */
    webpStats: (converted: number, saved: string, pending: number | null) =>
      [converted > 0 && `${converted}장 변환 · ${saved} 절약`, pending && `변환 대기 ${pending}장`]
        .filter(Boolean)
        .join(" · "),
    webpStatsFailed: "WebP 통계를 불러오지 못했어요",
    updateTitle: "업데이트",
    updateCurrent: (version: string | null) => (version ? `Catchup v${version}` : "Catchup"),
    updateIdle: "새 버전이 있으면 여기에 알려 드려요",
    updateUpToDate: "최신 버전이에요",
    updateChecking: "확인하는 중…",
    updateFound: (version: string) => `새 버전이 있어요 · v${version}`,
    updateInstalling: "내려받는 중… 설치가 끝나면 Catchup이 다시 시작돼요",
    updateCheck: "업데이트 확인",
    updateInstall: "설치",
    updateCheckFailed: "업데이트를 확인하지 못했어요. 인터넷 연결을 확인해 주세요",
    updateInstallFailed: "업데이트를 설치하지 못했어요",
    autoUpdateCheck: "자동으로 업데이트 확인",
    autoUpdateCheckCaption: "시작할 때 하루 한 번까지 새 버전이 있는지 확인해요",
    footer: (version: string | null) =>
      [version && `v${version}`, "MIT OR Apache-2.0", "Inspired by Sukurini"].filter(Boolean).join(" · "),
  },
  // 미니 팝업 (DESIGN.md §6-3)
  popup: {
    title: "방금 딴 스크린샷",
    justNow: "방금 전",
    minutesAgo: (n: number) => `${n}분 전`,
    dragHint: "끌어서 붙여넣기",
    thumbLabel: "끌어서 붙여넣기. 클릭하면 PNG로 복사해요",
    copy: "복사",
    copied: "복사했어요",
    copyFailed: "복사하지 못했어요",
    dragFailed: "끌어 놓지 못했어요",
  },
} as const;
