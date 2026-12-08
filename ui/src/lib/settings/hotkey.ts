// 전역 단축키 문자열(예: "Alt+Shift+A")을 표시용 조각으로 나누고 KeyboardEvent를 조합으로 바꿉니다.
import { ko } from "../i18n/ko";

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

const CANONICAL_NAMED_KEYS: Record<string, string> = {
  space: "Space",
  spacebar: "Space",
  printscreen: "PrintScreen",
  prtsc: "PrintScreen",
  prtscn: "PrintScreen",
  printscrn: "PrintScreen",
  snapshot: "PrintScreen",
  insert: "Insert",
  ins: "Insert",
  home: "Home",
  end: "End",
  pageup: "PageUp",
  pgup: "PageUp",
  pagedown: "PageDown",
  pgdn: "PageDown",
  pagedn: "PageDown",
  left: "Left",
  arrowleft: "Left",
  up: "Up",
  arrowup: "Up",
  right: "Right",
  arrowright: "Right",
  down: "Down",
  arrowdown: "Down",
  delete: "Delete",
  del: "Delete",
};

/** `"Alt+Shift+A"` → `["Alt", "Shift", "A"]`. 비어 있으면 `[]`. */
export function splitHotkey(combo: string): string[] {
  return combo
    .split("+")
    .map((part) => part.trim())
    .filter(Boolean);
}

/** 수식 키 순서(`Ctrl+Alt+Shift+Win+<Key>`)와 대소문자를 정규화합니다. */
export function normalizeHotkey(combo: string): string {
  let ctrl = false;
  let alt = false;
  let shift = false;
  let win = false;
  let mainKey: string | null = null;

  for (const token of splitHotkey(combo)) {
    const lower = token.toLowerCase();
    if (lower === "ctrl" || lower === "control") ctrl = true;
    else if (lower === "alt") alt = true;
    else if (lower === "shift") shift = true;
    else if (lower === "win" || lower === "windows") win = true;
    else if (/^[a-z0-9]$/i.test(token)) mainKey = token.toUpperCase();
    else if (/^f([1-9]|1\d|2[0-4])$/i.test(token)) mainKey = token.toUpperCase();
    else mainKey = CANONICAL_NAMED_KEYS[lower] ?? token;
  }

  if (!mainKey) return "";
  const parts: string[] = [];
  if (ctrl) parts.push("Ctrl");
  if (alt) parts.push("Alt");
  if (shift) parts.push("Shift");
  if (win) parts.push("Win");
  parts.push(mainKey);
  return parts.join("+");
}

/** 잘 알려진 다른 앱·시스템 단축키와 겹치면 경고 문구를 돌려줍니다. */
export function knownShortcutWarning(combo: string): string | null {
  const normalized = normalizeHotkey(combo);
  if (!normalized) return null;
  const usage = ko.settings.hotkeyConflicts[normalized];
  return usage ? ko.settings.hotkeyConflictWarning(usage) : null;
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
