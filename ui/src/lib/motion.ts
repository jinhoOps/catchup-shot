// 시그니처 모션 "쏙" (DESIGN.md §5). 모션 줄이기면 scale 없이 opacity만 씁니다.

const EASE = "cubic-bezier(0.16, 1, 0.3, 1)";

/** 카드 누름 시간. Enter 복사 후 창을 닫기 전에 이만큼 기다립니다. */
export const PRESS_MS = 160;

export const reducedMotion = () => window.matchMedia("(prefers-reduced-motion: reduce)").matches;

/** 카드가 160ms 동안 scale(0.97)로 눌렸다 돌아옵니다. */
export function press(el: Element | null) {
  if (!el) return;
  const frames = reducedMotion()
    ? [{ opacity: 1 }, { opacity: 0.7 }, { opacity: 1 }]
    : [{ transform: "scale(1)" }, { transform: "scale(0.97)" }, { transform: "scale(1)" }];
  el.animate(frames, { duration: PRESS_MS, easing: EASE });
}
