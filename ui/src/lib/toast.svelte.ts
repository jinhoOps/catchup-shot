// 토스트는 한 번에 하나만 보입니다(DESIGN.md §7). 새 토스트가 오면 이전 것을 바로 바꿉니다.
import { ko } from "./i18n/ko";

/** 토스트가 떠 있는 시간 (DESIGN.md §5 "1.6초 뒤 사라집니다") */
export const TOAST_MS = 1600;

export interface ToastItem {
  /** 같은 문구가 연달아 와도 애니메이션을 다시 돌리기 위한 키 */
  key: number;
  message: string;
}

let seq = 0;
let timer: ReturnType<typeof setTimeout> | undefined;

export const toast = $state<{ current: ToastItem | null }>({ current: null });

/** 토스트를 띄웁니다. 떠 있던 토스트는 바로 바뀝니다. */
export function showToast(message: string) {
  clearTimeout(timer);
  toast.current = { key: ++seq, message };
  timer = setTimeout(() => (toast.current = null), TOAST_MS);
}

/** IPC 에러(보통 문자열)를 사람이 읽을 문구로 바꿔 토스트로 보여 줍니다. */
export function showError(err: unknown) {
  console.error(err);
  const message =
    typeof err === "string" ? err : err instanceof Error ? err.message : ko.commandFailed;
  showToast(message.trim() || ko.commandFailed);
}
