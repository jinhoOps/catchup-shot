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
} as const;
