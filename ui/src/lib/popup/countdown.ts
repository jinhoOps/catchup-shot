// 미니 팝업 자동 닫기 타이머. 붙잡는 이유(포인터가 위에 있음, 끌기 중, 복사 중)가 하나라도 있으면 멈춥니다.

/** 붙잡았다 놓은 뒤에 남은 시간이 이보다 짧으면 이만큼은 더 보여 줍니다. */
const MIN_AFTER_RELEASE_MS = 1500;

export type HoldReason = "hover" | "drag" | "copy" | "edit" | "install";

export class Countdown {
  readonly #duration: number;
  readonly #ondone: () => void;
  #remaining: number;
  #deadline = 0;
  #timer: ReturnType<typeof setTimeout> | undefined;
  readonly #holds = new Set<HoldReason>();

  constructor(durationMs: number, ondone: () => void) {
    this.#duration = durationMs;
    this.#ondone = ondone;
    this.#remaining = durationMs;
  }

  /** 처음부터 다시 셉니다. 붙잡혀 있으면 놓일 때 전체 시간부터 셉니다. */
  restart() {
    this.#remaining = this.#duration;
    this.#schedule();
  }

  hold(reason: HoldReason) {
    if (this.#holds.has(reason)) return;
    if (this.#holds.size === 0 && this.#timer !== undefined) {
      clearTimeout(this.#timer);
      this.#timer = undefined;
      this.#remaining = Math.max(0, this.#deadline - Date.now());
    }
    this.#holds.add(reason);
  }

  release(reason: HoldReason) {
    if (!this.#holds.delete(reason) || this.#holds.size > 0) return;
    this.#remaining = Math.max(this.#remaining, MIN_AFTER_RELEASE_MS);
    this.#schedule();
  }

  stop() {
    clearTimeout(this.#timer);
    this.#timer = undefined;
  }

  #schedule() {
    this.stop();
    if (this.#holds.size > 0) return;
    this.#deadline = Date.now() + this.#remaining;
    this.#timer = setTimeout(() => {
      this.#timer = undefined;
      this.#ondone();
    }, this.#remaining);
  }
}
