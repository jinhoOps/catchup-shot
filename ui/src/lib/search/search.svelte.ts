// 갤러리 검색 상태: 디바운스, 늦게 온 응답 무시, OCR 진행 중 다시 검색 (DESIGN.md §6-2).
import { search } from "../api";
import type { ShotDto } from "../types";

/** 한 번에 받을 결과 수 */
export const SEARCH_LIMIT = 200;
/** 입력이 멈추고 이만큼 지나면 검색합니다. */
export const DEBOUNCE_MS = 150;
/** OCR이 진행되는 동안 같은 검색어로 다시 검색하는 최소 간격 */
export const REFRESH_MS = 1500;

export interface SearchResults {
  /** 이 결과를 받은 검색어(앞뒤 공백 제거). 입력창 값과 다를 수 있습니다(입력 중). */
  query: string;
  /** 백엔드가 돌려준 순서(관련도순) 그대로 */
  items: ShotDto[];
  failed: boolean;
}

export class ShotSearch {
  /** 입력창 값 (bind:value) */
  query = $state("");
  /** 마지막으로 받은 결과. null이면 검색 상태가 아닙니다(갤러리를 그대로 보여 줌). */
  results = $state<SearchResults | null>(null);

  /** 요청마다 올립니다. 응답의 번호가 최신이 아니면 버립니다. */
  #seq = 0;
  /** 마지막으로 보낸 검색어. 같은 검색어(공백만 다름)는 다시 보내지 않습니다. */
  #issued: string | null = null;
  #lastRun = 0;
  #debounce: ReturnType<typeof setTimeout> | undefined;
  #refresh: ReturnType<typeof setTimeout> | undefined;

  /** 입력창 값이 바뀐 뒤 부릅니다. */
  changed() {
    clearTimeout(this.#debounce);
    this.#debounce = undefined;
    const term = this.query.trim();
    if (!term) {
      this.#reset();
      return;
    }
    if (term === this.#issued) return;
    this.#debounce = setTimeout(() => {
      this.#debounce = undefined;
      void this.#run(term);
    }, DEBOUNCE_MS);
  }

  /** 검색어를 지우고 갤러리로 돌아갑니다. */
  clear() {
    clearTimeout(this.#debounce);
    this.#debounce = undefined;
    this.query = "";
    this.#reset();
  }

  /**
   * OCR이 진행됐을 때 부릅니다. 검색 중이면 새로 읽은 스크린샷이 나타나도록 같은 검색어로 다시 검색하되,
   * `REFRESH_MS`에 한 번만 보냅니다(마지막 호출도 결국 반영됨).
   */
  refresh() {
    if (this.#issued === null || this.#refresh !== undefined) return;
    const wait = Math.max(0, this.#lastRun + REFRESH_MS - Date.now());
    this.#refresh = setTimeout(() => {
      this.#refresh = undefined;
      // 입력 중이면 곧 나갈 검색이 최신 결과를 가져옵니다.
      if (this.#issued !== null && this.#debounce === undefined) void this.#run(this.#issued);
    }, wait);
  }

  /** `shot:updated`: 결과에 있으면 바꿉니다. 이벤트에는 snippet이 없으므로 기존 것을 둡니다. */
  update(shot: ShotDto) {
    const items = this.results?.items;
    const i = items?.findIndex((s) => s.id === shot.id) ?? -1;
    if (!items || i < 0) return;
    items[i] = { ...shot, snippet: shot.snippet ?? items[i]?.snippet ?? null };
  }

  /** `shot:removed` */
  remove(id: number) {
    if (this.results) this.results.items = this.results.items.filter((s) => s.id !== id);
  }

  dispose() {
    clearTimeout(this.#debounce);
    clearTimeout(this.#refresh);
    this.#seq += 1;
  }

  #reset() {
    clearTimeout(this.#refresh);
    this.#refresh = undefined;
    this.#seq += 1; // 진행 중인 요청의 응답을 버립니다.
    this.#issued = null;
    this.results = null;
  }

  async #run(term: string) {
    const seq = ++this.#seq;
    this.#issued = term;
    this.#lastRun = Date.now();
    try {
      const items = await search(term, SEARCH_LIMIT);
      if (seq === this.#seq) this.results = { query: term, items, failed: false };
    } catch (err) {
      if (seq !== this.#seq) return;
      console.error(err);
      this.results = { query: term, items: [], failed: true };
      // 같은 검색어를 다시 입력하면 다시 시도합니다.
      this.#issued = null;
    }
  }
}
