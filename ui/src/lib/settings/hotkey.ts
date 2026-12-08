// 전역 단축키 문자열(예: "Ctrl+Alt+S")을 표시용 조각으로 나누고 KeyboardEvent를 조합으로 바꿉니다.

const MODIFIER_KEYS = new Set(["Control", "Alt", "Shift", "Meta", "OS"]);

const NAMED_CODES: Record<string, string> = {
  Space: "Space",
  PrintScreen: "PrintScreen",
  Insert: "Insert",
  Home: "Home",
  End: "End",
  PageUp: "PageUp",
  PageDown: "PageDown",
  ArrowLeft: "Left",
  ArrowUp: "Up",
  ArrowRight: "Right",
  ArrowDown: "Down",
};

/** `"Ctrl+Alt+S"` → `["Ctrl", "Alt", "S"]`. 비어 있으면 `[]`. */
export function splitHotkey(combo: string): string[] {
  return combo
    .split("+")
    .map((part) => part.trim())
    .filter(Boolean);
}

/** 녹화 중 키 입력을 해석합니다. `code` 기준으로 읽어 한글 IME 상태에서도 동작합니다. */
export function eventToHotkey(
  e: KeyboardEvent,
):
  | { kind: "ignore" }
  | { kind: "cancel" }
  | { kind: "clear" }
  | { kind: "need-modifier" }
  | { kind: "unsupported" }
  | { kind: "combo"; value: string } {
  if (MODIFIER_KEYS.has(e.key)) {
    return { kind: "ignore" };
  }
  if (e.key === "Escape") {
    return { kind: "cancel" };
  }
  if ((e.key === "Backspace" || e.key === "Delete") && !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey) {
    return { kind: "clear" };
  }

  const keyName = codeToKeyName(e.code);
  if (!keyName) {
    return { kind: "unsupported" };
  }
  if (!(e.ctrlKey || e.altKey || e.metaKey)) {
    return { kind: "need-modifier" };
  }

  const parts: string[] = [];
  if (e.ctrlKey) parts.push("Ctrl");
  if (e.altKey) parts.push("Alt");
  if (e.shiftKey) parts.push("Shift");
  if (e.metaKey) parts.push("Win");
  parts.push(keyName);
  return { kind: "combo", value: parts.join("+") };
}

function codeToKeyName(code: string): string | null {
  if (/^Key[A-Z]$/.test(code)) {
    return code.slice(3);
  }
  if (/^Digit[0-9]$/.test(code)) {
    return code.slice(5);
  }
  const fMatch = /^F([1-9]|1\d|2[0-4])$/.exec(code);
  if (fMatch) {
    return code;
  }
  return NAMED_CODES[code] ?? null;
}
