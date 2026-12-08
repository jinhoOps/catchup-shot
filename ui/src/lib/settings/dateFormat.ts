// 날짜 폴더 형식 검증과 미리보기. Rust `catchup_core::date_folder`와 같은 규칙을 따릅니다.

export const DEFAULT_DATE_FOLDER_FORMAT = "yyyy-MM-dd";

const MAX_FORMAT_CHARS = 64;
const FORBIDDEN_RE = /[<>:"|?*\x00-\x1f]/; // eslint-disable-line no-control-regex
const RESERVED_NAMES = new Set([
  "CON",
  "PRN",
  "AUX",
  "NUL",
  "COM1",
  "COM2",
  "COM3",
  "COM4",
  "COM5",
  "COM6",
  "COM7",
  "COM8",
  "COM9",
  "LPT1",
  "LPT2",
  "LPT3",
  "LPT4",
  "LPT5",
  "LPT6",
  "LPT7",
  "LPT8",
  "LPT9",
]);

const TOKENS = ["yyyy", "yy", "MM", "M", "dd", "d", "HH", "mm"] as const;
const DATE_TOKENS = new Set<string>(["yyyy", "yy", "MM", "M", "dd", "d"]);

function hasDateToken(segment: string): boolean {
  let rest = segment;
  while (rest.length > 0) {
    const matched = TOKENS.find((t) => rest.startsWith(t));
    if (matched) {
      if (DATE_TOKENS.has(matched)) return true;
      rest = rest.slice(matched.length);
    } else {
      const cp = rest.codePointAt(0);
      rest = rest.slice(cp !== undefined && cp > 0xffff ? 2 : 1);
    }
  }
  return false;
}

function validateSegment(seg: string): string | null {
  if (!seg) return "빈 폴더 구분(//)은 쓸 수 없어요";
  if (seg === "." || seg === "..") return "폴더 이름으로 . 또는 ..은 쓸 수 없어요";
  if (seg.endsWith(".") || seg.endsWith(" ")) return "폴더 이름 끝에는 점이나 공백을 둘 수 없어요";
  const base = (seg.split(".")[0] ?? seg).toUpperCase();
  if (RESERVED_NAMES.has(base)) return "Windows 예약 폴더 이름은 쓸 수 없어요";
  return null;
}

/** 날짜 폴더 형식을 검증하고 문제가 있으면 한국어 에러 문구, 정상이면 `null`을 돌려줍니다. */
export function validateDateFolderFormat(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) return "날짜 형식을 입력해 주세요";
  if ([...trimmed].length > MAX_FORMAT_CHARS) return "날짜 형식은 64자 이하로 입력해 주세요";
  if (trimmed.startsWith("/") || trimmed.startsWith("\\") || trimmed.endsWith("/") || trimmed.endsWith("\\")) {
    return "맨 앞이나 맨 뒤에는 슬래시를 쓸 수 없어요";
  }
  if (FORBIDDEN_RE.test(trimmed)) return '폴더 이름에 < > : " | ? * 문자는 쓸 수 없어요';

  let foundDateToken = false;
  for (const seg of trimmed.split(/[\\/]/)) {
    const err = validateSegment(seg);
    if (err) return err;
    if (hasDateToken(seg)) foundDateToken = true;
  }
  if (!foundDateToken) return "yyyy, yy, MM, M, dd, d 중 하나 이상을 포함해야 해요";
  return null;
}

function renderSegment(segment: string, date: Date): string {
  const year = date.getFullYear();
  const month = date.getMonth() + 1;
  const day = date.getDate();
  const hour = date.getHours();
  const minute = date.getMinutes();

  let out = "";
  let rest = segment;
  while (rest.length > 0) {
    const matched = TOKENS.find((t) => rest.startsWith(t));
    if (matched) {
      switch (matched) {
        case "yyyy":
          out += String(year).padStart(4, "0");
          break;
        case "yy":
          out += String(((year % 100) + 100) % 100).padStart(2, "0");
          break;
        case "MM":
          out += String(month).padStart(2, "0");
          break;
        case "M":
          out += String(month);
          break;
        case "dd":
          out += String(day).padStart(2, "0");
          break;
        case "d":
          out += String(day);
          break;
        case "HH":
          out += String(hour).padStart(2, "0");
          break;
        case "mm":
          out += String(minute).padStart(2, "0");
          break;
      }
      rest = rest.slice(matched.length);
    } else {
      const cp = rest.codePointAt(0);
      const step = cp !== undefined && cp > 0xffff ? 2 : 1;
      out += rest.slice(0, step);
      rest = rest.slice(step);
    }
  }
  return out;
}

/** 유효한 날짜 형식이면 `sampleDate` 기준 `\\` 구분 미리보기 문자열을, 아니면 `null`을 돌려줍니다. */
export function formatDateFolderPreview(raw: string, sampleDate = new Date(2026, 11, 8, 12, 57)): string | null {
  if (validateDateFolderFormat(raw) !== null) return null;
  const segments = raw
    .trim()
    .split(/[\\/]/)
    .map((seg) => renderSegment(seg, sampleDate));
  for (const seg of segments) {
    if (FORBIDDEN_RE.test(seg) || validateSegment(seg) !== null) return null;
  }
  return segments.join("\\");
}
