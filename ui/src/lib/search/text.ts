// 검색 결과 줄과 카드의 일치 문구에 쓰는 글자 처리. DOM과 IPC를 모르는 순수 함수만 둡니다.

/** 일치 문구 한 조각. `hit`이면 `--tomato-soft` 배경으로 표시합니다. */
export interface Segment {
  text: string;
  hit: boolean;
}

/** 카드 폭(3열 ≈ 220px, 12px 글자)에서 첫 일치 앞에 남겨 둘 글자 수 */
export const SNIPPET_LEAD = 8;

const escapeRegExp = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/**
 * 검색어의 공백 한 칸은 OCR 문구의 줄바꿈이나 여러 칸 공백과도 맞게 봅니다. 검색은 단어마다 따로
 * 맞추므로, 단어가 여럿이면 이어진 문구를 먼저 찾고 따로 떨어진 단어도(긴 단어부터) 표시합니다.
 */
function queryPattern(query: string): RegExp | null {
  const words = query.trim().split(/\s+/).filter(Boolean);
  if (words.length === 0) return null;
  const phrase = words.map(escapeRegExp).join("\\s+");
  const singles = words.length > 1 ? [...words].sort((a, b) => b.length - a.length).map(escapeRegExp) : [];
  // `u` + `i`: 유니코드 대소문자 무시. 인덱스는 원문 기준이라 조각을 그대로 자를 수 있습니다.
  return new RegExp([phrase, ...singles].join("|"), "giu");
}

/**
 * OCR 일치 문구를 검색어 기준으로 나눕니다. 대소문자를 무시하고 모든 일치를 표시합니다.
 * 한 줄 말줄임에 일치 부분이 가려지지 않도록, 첫 일치가 `lead`글자보다 뒤에 있으면 앞을 "…"로 줄입니다.
 * `{@html}` 없이 그리기 위해 조각 배열을 돌려줍니다.
 */
export function highlight(snippet: string, query: string, lead = SNIPPET_LEAD): Segment[] {
  let text = snippet.replace(/\s+/g, " ").trim();
  const re = queryPattern(query);
  if (!re || !text) return text ? [{ text, hit: false }] : [];

  const first = text.search(re);
  if (first > lead) {
    let start = first - lead;
    // 서로게이트 쌍(이모지, 일부 한자) 가운데를 자르지 않습니다.
    if (/[\uDC00-\uDFFF]/.test(text.charAt(start))) start += 1;
    text = `…${text.slice(start).trimStart()}`;
  }

  const out: Segment[] = [];
  let last = 0;
  for (const m of text.matchAll(re)) {
    const at = m.index;
    if (m[0].length === 0) continue;
    if (at > last) out.push({ text: text.slice(last, at), hit: false });
    out.push({ text: m[0], hit: true });
    last = at + m[0].length;
  }
  if (last < text.length) out.push({ text: text.slice(last), hit: false });
  return out;
}

/** 받침 있는 숫자 읽기: 0 영, 1 일, 3 삼, 6 육, 7 칠, 8 팔 */
const DIGITS_WITH_FINAL = "013678";

/**
 * 검색어 뒤에 붙일 주격 조사 "이"/"가". 한글은 받침으로 정하고, 숫자는 읽는 소리로,
 * 라틴 문자는 l·m·n으로 끝나면(로그인, 토탈) "이"로 어림합니다. 그 밖에는 "가".
 */
export function subjectParticle(word: string): "이" | "가" {
  const ch = word.trim().slice(-1);
  if (!ch) return "가";
  const code = ch.charCodeAt(0);
  if (code >= 0xac00 && code <= 0xd7a3) return (code - 0xac00) % 28 === 0 ? "가" : "이";
  if (/[0-9]/.test(ch)) return DIGITS_WITH_FINAL.includes(ch) ? "이" : "가";
  if (/[lmn]/i.test(ch)) return "이";
  return "가";
}
