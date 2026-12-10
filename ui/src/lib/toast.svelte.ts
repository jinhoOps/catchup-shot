// 토스트는 한 번에 하나만 보입니다(DESIGN.md §7). 새 토스트가 오면 이전 것을 바로 바꿉니다.
import { ko } from "./i18n/ko";

/** 토스트가 떠 있는 시간 (DESIGN.md §5 "1.6초 뒤 사라집니다") */
export const TOAST_MS = 1600;
/** 버튼(예: "폴더에서 열기")이 달린 토스트는 누를 시간을 주려고 더 오래 둡니다. */
export const ACTION_TOAST_MS = 4000;

/** 토스트 오른쪽 버튼. */
export interface ToastAction {
  label: string;
  run: () => void;
}

export interface ToastItem {
  /** 같은 문구가 연달아 와도 애니메이션을 다시 돌리기 위한 키 */
  key: number;
  message: string;
  action?: ToastAction;
  /** 떠 있는 시간(ms) */
  duration: number;
}

let seq = 0;
let timer: ReturnType<typeof setTimeout> | undefined;

export const toast = $state<{ current: ToastItem | null }>({ current: null });

/** 토스트를 띄웁니다. 떠 있던 토스트는 바로 바뀝니다. `action`이 있으면 버튼을 달고 더 오래 둡니다. */
export function showToast(message: string, action?: ToastAction) {
  clearTimeout(timer);
  const duration = action ? ACTION_TOAST_MS : TOAST_MS;
  toast.current = { key: ++seq, message, action, duration };
  timer = setTimeout(() => (toast.current = null), duration);
}

/** 떠 있는 토스트를 바로 닫습니다. */
export function dismissToast() {
  clearTimeout(timer);
  toast.current = null;
}

/** IPC 에러(보통 문자열)를 사람이 읽을 문구로 바꿔 토스트로 보여 줍니다. */
export function showError(err: unknown) {
  console.error(err);
  const message =
    typeof err === "string" ? err : err instanceof Error ? err.message : ko.commandFailed;
  showToast(message.trim() || ko.commandFailed);
}
