// UI 문자열. 말투는 DESIGN.md §2를 따르고, 토마토 말장난은 화면당 한 번만 씁니다.

export const ko = {
  appName: "Catchup",
  today: "오늘",
  yesterday: "어제",
  freshToday: (n: number) => `새로 딴 스크린샷 ${n}`,
  emptyTitle: "아직 딴 스크린샷이 없어요.",
  emptyHint: "Win + Shift + S로 하나 찍어 보세요",
  indexing: (done: number, total: number) => `불러오는 중 ${done}/${total}`,
  loadFailed: "목록을 불러오지 못했어요",
  thumbLoading: "썸네일 준비 중",
  shotList: "스크린샷 목록",
  shotLabel: (fileName: string, time: string, size: string) =>
    [fileName, time, size].filter(Boolean).join(", "),
  newBadge: "새 스크린샷",
  copyButton: "PNG로 복사",
  copied: "쏙! PNG로 복사했어요",
  commandFailed: "작업을 끝내지 못했어요",
  // 푸터 단축키 힌트 (DESIGN.md §6-1)
  hintCopy: "PNG 복사",
  hintReveal: "폴더에서 보기",
  hintDrag: "끌어서 바로 붙여넣기",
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
