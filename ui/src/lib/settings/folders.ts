// 감시 폴더 목록 다루기. Windows 경로이므로 대소문자와 구분자, 끝 역슬래시를 무시하고 비교합니다(CLAUDE.md §4-4).
import { ko } from "../i18n/ko";

function normalize(path: string): string {
  const p = path.replaceAll("/", "\\").toLowerCase();
  // "C:\"처럼 드라이브 루트의 역슬래시는 남깁니다.
  return /^[a-z]:\\$/.test(p) ? p : p.replace(/\\+$/, "");
}

export const samePath = (a: string, b: string) => normalize(a) === normalize(b);

/** 경로에서 마지막 폴더 이름을 꺼냅니다. 드라이브 루트("C:\\")면 그대로 돌려줍니다. */
export function folderDisplayName(path: string): string {
  if (/^[a-zA-Z]:[\\/]?$/.test(path)) return path;
  const trimmed = path.replace(/[\\/]+$/, "");
  const parts = trimmed.split(/[\\/]+/).filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

/** 폴더를 끝에 더합니다. 이미 있으면 null. */
export function withFolder(list: readonly string[], path: string): string[] | null {
  return list.some((p) => samePath(p, path)) ? null : [...list, path];
}

/** 폴더를 뺍니다. 원본 파일은 건드리지 않고 감시 목록에서만 빠집니다. */
export function withoutFolder(list: readonly string[], path: string): string[] {
  return list.filter((p) => !samePath(p, path));
}

/** IPC 에러(보통 문자열)를 화면에 보일 문구로 바꿉니다. */
export function errorText(err: unknown, fallback: string = ko.commandFailed): string {
  console.error(err);
  const message = typeof err === "string" ? err : err instanceof Error ? err.message : "";
  return message.trim() || fallback;
}
