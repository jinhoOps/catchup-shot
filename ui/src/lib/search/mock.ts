// 개발 전용: 검색 IPC의 가짜 구현. dev/mock.ts가 부릅니다(프로덕션 번들에 들어가지 않음).
//   목 항목마다 한·영·일 가짜 OCR 글자를 붙이고, `search`는 대소문자 무시 부분 문자열로 찾습니다.
//   응답은 40~300ms 사이로 들쭉날쭉하게 늦춰서 늦게 온 응답 무시를 확인할 수 있게 합니다.
//   ?ocr=1        최신 30개는 아직 안 읽은 상태로 시작해 약 20초 동안 index:progress를 보냅니다.
//   ?searchfail=1 search가 에러를 냄
import { emit } from "@tauri-apps/api/event";
import { EVENTS, type IndexProgress, type ShotDto } from "../types";

const LINES = [
  // 한국어
  "주문이 결제 완료되었습니다",
  "상태: 결제 완료 12건 · 대기 3건",
  "방금 결제 완료했어! 영수증 보내 줄게",
  "회의록 — 3분기 로드맵 정리, 담당자 확인 필요",
  "카카오톡 알림: 새 메시지 3개",
  "배송 조회: 내일 오전 도착 예정입니다",
  "비밀번호를 다시 입력해 주세요",
  "영수증 번호 2026-1207-88 합계 32,000원",
  "오늘 점심 메뉴는 김치찌개와 계란말이",
  // English
  "Build failed: error TS2322 in Gallery.svelte line 214",
  "Invoice #4821 Total $129.00 Due Dec 15",
  "Meeting notes: Q3 roadmap review with the design team",
  "Slack — #design-review 5 new messages",
  "Payment completed. Thank you for your order",
  "404 Not Found — The page you requested does not exist",
  "Deploy succeeded on main (3m 12s)",
  // 日本語
  "会議の議事録：第3四半期ロードマップ",
  "東京駅 3番線 快速 発車時刻 14:32",
  "ご注文ありがとうございます。お支払いが完了しました",
  "エラー：ファイルが見つかりません",
  "明日の天気は晴れ時々くもり",
];

/** k번째(최신순) 목 항목의 OCR 줄. 9개 중 하나는 글자가 없는 화면입니다. */
function linesFor(k: number): string[] {
  if (k % 9 === 8) return [];
  const pick = (i: number) => LINES[i % LINES.length] ?? "";
  return [pick(k * 7), pick(k * 3 + 1), pick(k * 5 + 2)];
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** 검색 커맨드 이름 → 처리 함수. `shots`는 list_shots가 쓰는 같은 배열(최신순)입니다. */
export function searchMock(
  shots: ShotDto[],
  params: URLSearchParams,
  /** k번째 항목의 OCR 줄을 바꿉니다(?demo=1). */
  lines: (k: number) => string[] = linesFor,
): Record<string, (args: unknown) => unknown> {
  const text = new Map<number, string[]>(shots.map((s, k) => [s.id, lines(k)]));
  /** OCR을 마친 항목 */
  const read = new Set<number>(shots.map((s) => s.id));
  const fail = params.get("searchfail") === "1";

  if (params.get("ocr") === "1") {
    // 실제 pending_ocr처럼 최신부터 읽습니다.
    const pending = shots.slice(0, 30).map((s) => s.id);
    pending.forEach((id) => read.delete(id));
    const total = pending.length;
    const every = 20_000 / Math.max(1, total);
    let done = 0;
    const send = () => emit(EVENTS.indexProgress, { done, total } satisfies IndexProgress);
    // 갤러리가 listen을 마칠 때까지 잠깐 기다립니다.
    setTimeout(() => {
      void send();
      const timer = setInterval(() => {
        const id = pending[done];
        if (id !== undefined) read.add(id);
        done += 1;
        void send();
        if (done >= total) clearInterval(timer);
      }, every);
    }, 800);
  }

  return {
    search: async (args) => {
      const { query, limit } = args as { query: string; limit: number };
      await sleep(40 + Math.random() * 260);
      if (fail) throw "검색 색인을 열지 못했어요";
      const q = query.trim().toLowerCase();
      const out: ShotDto[] = [];
      for (const shot of shots) {
        if (out.length >= limit) break;
        if (!q || !read.has(shot.id)) continue;
        const lines = text.get(shot.id) ?? [];
        const i = lines.findIndex((l) => l.toLowerCase().includes(q));
        if (i < 0) continue;
        // 일치한 줄과 다음 줄을 이어 붙여 긴 문구(말줄임)도 확인합니다.
        const snippet = lines.slice(i, i + 2).join("\n");
        out.push({ ...shot, snippet });
      }
      console.info(`[mock] search "${query}" → ${out.length}`);
      return out;
    },
  };
}
