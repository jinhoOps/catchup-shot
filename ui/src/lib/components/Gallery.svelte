<script lang="ts">
  import { onMount, tick } from "svelte";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import {
    copyOriginal,
    copyPng,
    copyShotFiles,
    copyShotText,
    getIndexProgress,
    hideGallery,
    listShots,
    openEditor,
    openSettings,
    reveal,
    startDrag,
    startDragMany,
    trashShots,
  } from "../api";
  import { groupByDay, insertionIndex } from "../format";
  import { ko } from "../i18n/ko";
  import { press } from "../motion";
  import { COLS, nextId, SEARCH_COLS, type NavGroup, type NavKey } from "../nav";
  import { ShotSearch } from "../search/search.svelte";
  import { subjectParticle } from "../search/text";
  import { showError, showToast } from "../toast.svelte";
  import { EVENTS, type IndexProgress, type ShotDto, type ShotRemoved } from "../types";
  import IconButton from "./IconButton.svelte";
  import Mark from "./Mark.svelte";
  import OcrProgress from "./OcrProgress.svelte";
  import SearchField from "./SearchField.svelte";
  import ShotCard from "./ShotCard.svelte";
  import Toast from "./Toast.svelte";

  const PAGE_SIZE = 60;
  /** Enter 복사 뒤 카드 누름(160ms)이 끝나고 창을 닫을 때까지 */
  const HIDE_AFTER_COPY_MS = 200;
  /** 창을 떠나 있던 시간이 이보다 길면 다시 열 때 선택을 잊습니다. */
  const FORGET_SELECTION_MS = 2 * 60 * 1000;
  const NAV_KEYS = new Set<string>(["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"]);

  let shots = $state<ShotDto[]>([]);
  let cursor = $state<number | null>(null);
  let hasMore = $state(true);
  let loading = $state(false);
  let failed = $state(false);
  let progress = $state<IndexProgress | null>(null);
  let sentinel = $state<HTMLDivElement>();
  let scroller = $state<HTMLDivElement>();
  let searchInput = $state<HTMLInputElement>();

  const finder = new ShotSearch();

  /** 선택된 카드. 처음에는 없고, ↓/→ 또는 클릭으로 고릅니다. */
  let selectedId = $state<number | null>(null);
  let contextMenu = $state<{ shot: ShotDto; x: number; y: number } | null>(null);
  /** 우클릭 메뉴가 "휴지통으로 옮길까요?" 확인으로 바뀐 상태 */
  let confirmingTrash = $state(false);
  let trashCancelButton = $state<HTMLButtonElement>();
  let menuEl = $state<HTMLDivElement>();

  const groups = $derived(groupByDay(shots));
  const isEmpty = $derived(shots.length === 0 && !hasMore && !failed);

  /** 검색 상태: 결과를 받은 뒤부터 날짜 그룹 대신 3열 결과를 보여 줍니다 (DESIGN.md §6-2). */
  const results = $derived(finder.results);
  const searching = $derived(results !== null);
  /** 화살표 이동과 Enter가 보는 지금 화면의 카드 */
  const navGroups = $derived<NavGroup[]>(results ? [{ items: results.items }] : groups);
  const navCols = $derived(results ? SEARCH_COLS : COLS);
  const visible = $derived(results ? results.items : shots);
  /** 지금 화면에 있는 선택. 검색으로 가려진 카드는 선택이 아닌 것으로 봅니다. */
  const activeId = $derived(
    selectedId !== null && visible.some((s) => s.id === selectedId) ? selectedId : null,
  );
  // 로빙 tabindex: 선택된 카드, 없으면 첫 카드만 Tab으로 들어올 수 있습니다.
  const tabbableId = $derived(activeId ?? visible[0]?.id ?? null);

  /**
   * Ctrl/Shift+클릭으로 고른 여러 장(탐색기와 같은 규칙). 비어 있으면 평소처럼 선택한 한 장만 다룹니다.
   * 검색으로 가려진 카드는 빼고, 화면 순서(최신순)로 끌거나 복사합니다.
   */
  let picked = $state<number[]>([]);
  /** Shift+클릭 범위의 시작 카드 */
  let anchorId: number | null = null;
  const pickedVisible = $derived.by(() => {
    if (picked.length === 0) return [];
    const set = new Set(picked);
    return visible.filter((s) => set.has(s.id)).map((s) => s.id);
  });
  /** 한 장이라도 골랐으면 "고르는 중": 모든 카드에 고르기 동그라미를 보이고 끌기·복사가 고른 장을 따릅니다. */
  const picking = $derived(pickedVisible.length > 0);
  const pickedSet = $derived(new Set(pickedVisible));

  const cardEl = (id: number) => document.getElementById(`shot-${id}`);

  /** 포커스가 옮겨 간 카드(키보드·클릭 공통). 여러 장 고르기는 바꾸지 않습니다. */
  function select(id: number) {
    selectedId = id;
  }

  /**
   * 카드 클릭: 보조키 없이 누르면 그 한 장만, Ctrl은 넣고 빼기, Shift는 기준 카드부터 범위.
   * `toggle`(카드의 고르기 동그라미)은 지금 선택된 카드를 끌어들이지 않고 이 카드만 넣고 뺍니다.
   */
  function pick(id: number, mods: { ctrl: boolean; shift: boolean; toggle?: boolean }) {
    if (mods.shift) {
      const ids = visible.map((s) => s.id);
      const from = ids.indexOf(anchorId ?? activeId ?? id);
      const to = ids.indexOf(id);
      if (from >= 0 && to >= 0) {
        const [a, b] = from <= to ? [from, to] : [to, from];
        picked = ids.slice(a, b + 1);
      } else {
        picked = [id];
      }
    } else if (mods.toggle) {
      picked = picked.includes(id) ? picked.filter((x) => x !== id) : [...picked, id];
      anchorId = id;
    } else if (mods.ctrl) {
      // 처음 Ctrl+클릭이면 지금 선택된 카드도 함께 고른 것으로 봅니다.
      const base = picked.length > 0 ? picked : activeId !== null && activeId !== id ? [activeId] : [];
      picked = base.includes(id) ? base.filter((x) => x !== id) : [...base, id];
      anchorId = id;
    } else {
      picked = [];
      anchorId = id;
    }
    selectedId = id;
  }

  function clearPicked() {
    picked = [];
  }

  /** 여러 장 고르기와 선택한 한 장을 모두 풉니다. 카드에 남은 포커스도 내려놓습니다. */
  function clearSelection() {
    picked = [];
    anchorId = null;
    selectedId = null;
    const focused = document.activeElement;
    if (focused instanceof HTMLElement && focused.closest('[role="option"]')) focused.blur();
  }

  /** 빈 곳에서 이만큼 끌어야 사각형 고르기로 봅니다(그보다 짧으면 빈 곳 클릭). */
  const MARQUEE_THRESHOLD_PX = 4;
  /** 포인터가 목록 위아래 끝에서 이 안쪽이면 저절로 스크롤합니다. */
  const MARQUEE_EDGE_PX = 40;

  /** 사각형 고르기 상자(스크롤 내용 좌표). 끄는 동안에만 있습니다. */
  let marquee = $state<{ x: number; y: number; w: number; h: number } | null>(null);
  let marqueeStart: { x: number; y: number; pointerId: number; base: number[]; moved: boolean } | null =
    null;
  let marqueePointer = { x: 0, y: 0 };
  let marqueeFrame = 0;

  /** 화면 좌표를 스크롤 내용 좌표로 바꿉니다. */
  function contentPoint(clientX: number, clientY: number) {
    const r = scroller!.getBoundingClientRect();
    return { x: clientX - r.left + scroller!.scrollLeft, y: clientY - r.top + scroller!.scrollTop };
  }

  /** 탐색기처럼 빈 곳에서 끌어 사각형으로 고릅니다. Ctrl·Shift를 누르고 시작하면 이미 고른 장에 더합니다. */
  function onScrollerPointerDown(e: PointerEvent) {
    if (e.button !== 0 || !scroller) return;
    const target = e.target as HTMLElement;
    if (target.closest('[role="option"], button, a, input')) return;
    // 스크롤바를 잡은 것이면 넘깁니다.
    if (e.clientX - scroller.getBoundingClientRect().left >= scroller.clientWidth) return;
    e.preventDefault();
    closeContextMenu();
    marqueeStart = {
      ...contentPoint(e.clientX, e.clientY),
      pointerId: e.pointerId,
      base: e.ctrlKey || e.shiftKey ? [...pickedVisible] : [],
      moved: false,
    };
    marqueePointer = { x: e.clientX, y: e.clientY };
    scroller.setPointerCapture(e.pointerId);
  }

  function onScrollerPointerMove(e: PointerEvent) {
    if (!marqueeStart || e.pointerId !== marqueeStart.pointerId) return;
    marqueePointer = { x: e.clientX, y: e.clientY };
    updateMarquee();
    if (marqueeStart.moved && !marqueeFrame) marqueeFrame = requestAnimationFrame(autoScrollMarquee);
  }

  function updateMarquee() {
    const start = marqueeStart;
    if (!start || !scroller) return;
    const p = contentPoint(marqueePointer.x, marqueePointer.y);
    if (!start.moved && Math.hypot(p.x - start.x, p.y - start.y) <= MARQUEE_THRESHOLD_PX) return;
    start.moved = true;
    const box = {
      x: Math.min(start.x, p.x),
      y: Math.min(start.y, p.y),
      w: Math.abs(p.x - start.x),
      h: Math.abs(p.y - start.y),
    };
    marquee = box;
    const inBox = (id: number) => {
      const el = cardEl(id);
      if (!el) return false;
      const c = el.getBoundingClientRect();
      const { x, y } = contentPoint(c.left, c.top);
      return x < box.x + box.w && x + c.width > box.x && y < box.y + box.h && y + c.height > box.y;
    };
    picked = visible.filter((s) => start.base.includes(s.id) || inBox(s.id)).map((s) => s.id);
  }

  /** 끄는 동안 포인터가 위아래 끝에 가까우면 그만큼 빠르게 스크롤하며 상자를 늘립니다. */
  function autoScrollMarquee() {
    marqueeFrame = 0;
    if (!marqueeStart || !scroller) return;
    const r = scroller.getBoundingClientRect();
    const y = marqueePointer.y;
    const dy =
      y < r.top + MARQUEE_EDGE_PX
        ? -Math.ceil((r.top + MARQUEE_EDGE_PX - y) / 4)
        : y > r.bottom - MARQUEE_EDGE_PX
          ? Math.ceil((y - (r.bottom - MARQUEE_EDGE_PX)) / 4)
          : 0;
    if (dy === 0) return;
    scroller.scrollTop += dy;
    updateMarquee();
    marqueeFrame = requestAnimationFrame(autoScrollMarquee);
  }

  function onScrollerPointerEnd(e: PointerEvent) {
    if (!marqueeStart || e.pointerId !== marqueeStart.pointerId) return;
    // 끌지 않고 빈 곳을 누르면 고른 장과 선택한 한 장을 모두 풉니다(탐색기와 같음).
    if (!marqueeStart.moved && !e.ctrlKey && !e.shiftKey) clearSelection();
    marqueeStart = null;
    marquee = null;
    cancelAnimationFrame(marqueeFrame);
    marqueeFrame = 0;
  }

  /** 키보드로 고른 카드에 포커스를 옮기고 보이게 스크롤합니다. */
  function selectAndReveal(id: number) {
    selectedId = id;
    const el = cardEl(id);
    if (!el) return;
    el.focus({ preventScroll: true });
    // 맨 윗줄이면 위의 결과 줄이나 날짜 헤더까지 보이도록 끝까지 올립니다.
    if (scroller && visible.findIndex((s) => s.id === id) < navCols) scroller.scrollTop = 0;
    else el.scrollIntoView({ block: "nearest" });
  }

  /** 방금 복사한 카드. 복사 버튼이 잠깐 체크 표시로 바뀝니다(편집 창 복사·저장 버튼과 같은 피드백). */
  let copiedId = $state<number | null>(null);
  let copiedTimer: ReturnType<typeof setTimeout> | undefined;

  function flashCopied(id: number) {
    copiedId = id;
    clearTimeout(copiedTimer);
    copiedTimer = setTimeout(() => (copiedId = null), 1400);
  }

  async function copy(id: number, hideAfter = false) {
    press(cardEl(id));
    try {
      await copyPng(id);
      flashCopied(id);
      showToast(ko.copied);
      if (hideAfter) setTimeout(() => hideGallery().catch(showError), HIDE_AFTER_COPY_MS);
    } catch (err) {
      showError(err);
    }
  }

  async function revealShot(id: number) {
    try {
      await reveal(id);
    } catch (err) {
      showError(err);
    }
  }

  function editShot(id: number) {
    openEditor(id).catch(showError);
  }

  function openContextMenu(id: number, e: MouseEvent) {
    const shot = visible.find((s) => s.id === id) ?? shots.find((s) => s.id === id);
    if (!shot) return;
    // 고르지 않은 카드를 우클릭하면 그 카드만 다룹니다(탐색기와 같음).
    if (!pickedSet.has(id)) clearPicked();
    const x = Math.max(8, Math.min(e.clientX, window.innerWidth - 196));
    const y = Math.max(8, Math.min(e.clientY, window.innerHeight - 250));
    contextMenu = { shot, x, y };
    confirmingTrash = false;
  }

  /**
   * 우클릭 메뉴 항목: 대상 id를 먼저 읽고 메뉴를 닫은 뒤 실행합니다. 메뉴를 닫으면 `contextMenu`가
   * 비므로 닫은 다음에 대상을 읽으면 안 됩니다.
   */
  function runMenuAction(action: (id: number) => unknown) {
    const id = contextMenu?.shot.id;
    closeContextMenu();
    if (id !== undefined) void action(id);
  }

  function closeContextMenu() {
    contextMenu = null;
    confirmingTrash = false;
  }

  /** 휴지통 대상: 고르는 중이면 고른 장 모두(우클릭한 카드도 그 안에 있음), 아니면 우클릭한 한 장. */
  const trashTargets = $derived(
    contextMenu === null ? [] : picking ? pickedVisible : [contextMenu.shot.id],
  );

  /** 메뉴 항목을 누르면 바로 옮기지 않고 같은 자리에서 한 번 더 묻습니다. 기본 포커스는 취소입니다. */
  async function askTrash() {
    confirmingTrash = true;
    await tick();
    trashCancelButton?.focus();
  }

  async function confirmTrash() {
    const ids = trashTargets;
    closeContextMenu();
    if (ids.length === 0) return;
    try {
      await trashShots(ids);
      showToast(ko.trashed(ids.length));
    } catch (err) {
      // 일부만 옮겼어도 옮긴 장은 shot:removed로 목록에서 빠집니다.
      showError(err);
    }
  }

  async function copyOriginalShot(id: number) {
    press(cardEl(id));
    try {
      await copyOriginal(id);
      flashCopied(id);
      showToast(ko.copiedOriginal);
    } catch (err) {
      showError(err);
    }
  }

  /** 색인해 둔 OCR 글자 전체를 복사합니다. 일부만 고르려면 편집 창의 글자 선택을 씁니다. */
  async function copyShotTextItem(id: number) {
    try {
      await copyShotText(id);
      showToast(ko.copiedText);
    } catch (err) {
      showError(err);
    }
  }

  async function drag(id: number) {
    try {
      // 고른 카드 중 하나를 끌면 고른 장을 모두, 아니면 그 한 장만 끕니다(탐색기와 같음).
      if (picking && pickedSet.has(id)) {
        await startDragMany(pickedVisible);
      } else {
        clearPicked();
        selectedId = id;
        await startDrag(id);
      }
    } catch (err) {
      showError(err);
    }
  }

  /** 고른 여러 장을 파일로 복사합니다. */
  async function copyPicked(hideAfter = false) {
    const ids = pickedVisible;
    if (ids.length === 0) return;
    for (const id of ids) press(cardEl(id));
    try {
      await copyShotFiles(ids);
      showToast(ko.copiedMany(ids.length));
      if (hideAfter) setTimeout(() => hideGallery().catch(showError), HIDE_AFTER_COPY_MS);
    } catch (err) {
      showError(err);
    }
  }

  /** 검색창에 포커스. `selectAll`이면 다시 열었을 때 바로 새 검색어를 칠 수 있게 전체 선택합니다. */
  function focusSearch(selectAll = false) {
    const el = searchInput;
    if (!el) return;
    el.focus({ preventScroll: true });
    if (selectAll) el.select();
    else el.setSelectionRange(el.value.length, el.value.length);
  }

  function clearSearch() {
    finder.clear();
    focusSearch();
  }

  /** Enter(복사 후 닫기) / Ctrl+Enter(폴더에서 보기) */
  function activate(id: number, e: KeyboardEvent) {
    e.preventDefault();
    if (e.repeat) return;
    if (e.ctrlKey) revealShot(id);
    else if (picking) void copyPicked(true);
    else copy(id, true);
  }

  function isEditable(t: EventTarget | null) {
    return t instanceof HTMLElement && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName));
  }

  /** 헤더 버튼(설정)에 포커스가 있으면 Enter는 그 버튼의 것입니다. */
  const isHeaderButton = (t: EventTarget | null) =>
    t instanceof HTMLButtonElement && t.closest('[role="option"]') === null;

  function openSettingsWindow() {
    // 갤러리는 포커스를 잃으면 스스로 숨습니다.
    openSettings().catch(showError);
  }

  /** 다른 곳에 포커스가 있을 때 검색창으로 넘길 키: 글자 한 개, Backspace, IME 처리 중. Space는 미리보기 몫. */
  const isTypingKey = (e: KeyboardEvent) =>
    !e.ctrlKey &&
    (e.key === "Backspace" || e.key === "Process" || ([...e.key].length === 1 && e.key !== " "));

  // 검색창 키 (DESIGN.md §8): ↓ 그리드로, Enter 선택(없으면 첫 결과) 복사, Ctrl+Enter 폴더에서 보기.
  function onSearchKeydown(e: KeyboardEvent) {
    if (e.isComposing || e.altKey || e.metaKey) return;
    if (e.key === "ArrowDown" && !e.ctrlKey && !e.shiftKey) {
      const id = activeId ?? visible[0]?.id;
      if (id === undefined) return;
      e.preventDefault();
      selectAndReveal(id);
      return;
    }
    if (e.key === "Enter" && !e.shiftKey) {
      // 갤러리(검색어 없음)에서는 고른 카드가 있을 때만. 검색 중이면 맨 위 결과가 기본입니다.
      const id = activeId ?? (searching ? visible[0]?.id : undefined);
      if (id !== undefined) activate(id, e);
    }
  }

  // DESIGN.md §8
  function onKeydown(e: KeyboardEvent) {
    if (e.defaultPrevented || e.isComposing || e.altKey || e.metaKey) return;
    // Esc: 우클릭 메뉴 닫기 → 여러 장 고르기 해제 → 검색어 지우기 → 창 닫기
    if (e.key === "Escape") {
      e.preventDefault();
      if (contextMenu) closeContextMenu();
      else if (picking) clearPicked();
      else if (finder.query) clearSearch();
      else hideGallery().catch(showError);
      return;
    }
    if (e.ctrlKey && !e.shiftKey && e.key.toLowerCase() === "c") {
      if (!isEditable(e.target) && picking) {
        e.preventDefault();
        if (!e.repeat) void copyPicked();
      } else if (!isEditable(e.target) && activeId !== null) {
        e.preventDefault();
        if (!e.repeat) void copyOriginalShot(activeId);
      }
      return;
    }
    // Ctrl+A: 지금 보이는 카드를 모두 고릅니다(검색창에서는 글자 전체 선택).
    if (e.ctrlKey && !e.shiftKey && e.key.toLowerCase() === "a" && !isEditable(e.target)) {
      e.preventDefault();
      picked = visible.map((s) => s.id);
      return;
    }
    if (isEditable(e.target)) return;
    // 글자 입력 → 바로 검색: 포커스만 옮기면 이 키의 글자는 검색창에 들어갑니다.
    if (isTypingKey(e)) {
      focusSearch();
      return;
    }
    if (NAV_KEYS.has(e.key) && !e.ctrlKey && !e.shiftKey) {
      const id = nextId(navGroups, activeId, e.key as NavKey, navCols);
      e.preventDefault();
      clearPicked();
      // 맨 윗줄에서 ↑는 검색창으로 돌아갑니다.
      if (e.key === "ArrowUp" && (id === null || id === activeId)) focusSearch();
      else if (id !== null) selectAndReveal(id);
      return;
    }
    if (e.key === "Enter" && !e.shiftKey && activeId !== null && !isHeaderButton(e.target)) {
      activate(activeId, e);
      return;
    }
    if (e.key === " " && !e.ctrlKey && !e.shiftKey && activeId !== null && !isHeaderButton(e.target)) {
      e.preventDefault();
      if (!e.repeat) editShot(activeId);
    }
  }

  async function loadMore() {
    if (loading || !hasMore) return;
    loading = true;
    try {
      const page = await listShots(cursor, PAGE_SIZE);
      const known = new Set(shots.map((s) => s.id));
      shots.push(...page.items.filter((s) => !known.has(s.id)));
      cursor = page.nextCursor;
      hasMore = page.nextCursor !== null;
      failed = false;
    } catch (err) {
      console.error(err);
      if (cursor !== null) {
        // 커서 항목이 지워졌으면 처음부터 다시 받습니다.
        shots = [];
        cursor = null;
      } else {
        failed = true;
        hasMore = false;
      }
    } finally {
      loading = false;
    }
  }

  function upsert(shot: ShotDto) {
    const i = shots.findIndex((s) => s.id === shot.id);
    if (i >= 0) {
      shots[i] = shot;
      return;
    }
    const at = insertionIndex(shots, shot);
    // 아직 안 받은 페이지 범위의 오래된 항목이면 그 페이지를 받을 때 들어옵니다.
    if (at === shots.length && hasMore) return;
    shots.splice(at, 0, shot);
  }

  onMount(() => {
    const unlisten: Promise<UnlistenFn>[] = [
      listen<ShotDto>(EVENTS.shotNew, (e) => upsert(e.payload)),
      listen<ShotDto>(EVENTS.shotUpdated, (e) => {
        upsert(e.payload);
        finder.update(e.payload);
      }),
      listen<ShotRemoved>(EVENTS.shotRemoved, (e) => {
        shots = shots.filter((s) => s.id !== e.payload.id);
        finder.remove(e.payload.id);
        if (selectedId === e.payload.id) selectedId = null;
      }),
      listen<IndexProgress>(EVENTS.indexProgress, (e) => {
        progress = e.payload.done < e.payload.total ? e.payload : null;
        // 새로 읽은 스크린샷이 결과에 나타나도록 (1.5초에 한 번, 마지막 진행도 반영)
        finder.refresh();
      }),
    ];
    // 숨긴 지 5분 뒤 destroy된 창을 다시 열면 다음 이벤트가 올 때까지 진행률이 비어 있으므로 지금 값을 받아 옵니다.
    // 그사이 이벤트가 먼저 왔다면(progress가 이미 채워졌거나 끝났다면) 덮어쓰지 않습니다.
    let progressEventSeen = false;
    unlisten.push(
      listen<IndexProgress>(EVENTS.indexProgress, () => {
        progressEventSeen = true;
      }),
    );
    getIndexProgress()
      .then((p) => {
        if (!progressEventSeen && p && p.done < p.total) progress = p;
      })
      .catch((err) => console.error(err));
    loadMore();
    focusSearch();
    // 갤러리는 숨겼다가 다시 보여 줍니다. 다시 열 때마다 검색창으로 돌아옵니다 (DESIGN.md §6-1 자동 포커스).
    // 한참 뒤에 다시 열면 그때 고르던 카드는 잊습니다. 편집 창에 다녀오는 정도는 이어서 씁니다.
    let blurredAt: number | null = null;
    const onWindowFocus = () => {
      if (blurredAt !== null && Date.now() - blurredAt >= FORGET_SELECTION_MS) clearSelection();
      blurredAt = null;
      focusSearch(true);
    };
    const onWindowBlur = () => {
      blurredAt = Date.now();
      closeContextMenu();
    };
    window.addEventListener("focus", onWindowFocus);
    window.addEventListener("blur", onWindowBlur);
    return () => {
      unlisten.forEach((p) => p.then((off) => off()));
      window.removeEventListener("focus", onWindowFocus);
      window.removeEventListener("blur", onWindowBlur);
      finder.dispose();
    };
  });

  // 검색에 들어갈 때 갤러리 스크롤 위치를 기억했다가 검색어를 지우면 되돌립니다.
  // 다른 검색어의 결과가 오면 맨 위부터 보여 줍니다(같은 검색어의 OCR 갱신은 그대로).
  let galleryScroll = 0;
  let shownQuery: string | null = null;
  $effect.pre(() => {
    const q = results?.query ?? null;
    if (q === shownQuery || !scroller) return;
    const el = scroller;
    if (shownQuery === null) galleryScroll = el.scrollTop;
    const target = q === null ? galleryScroll : 0;
    shownQuery = q;
    tick().then(() => (el.scrollTop = target));
  });

  // 목록 끝이 보이면 다음 페이지를 받습니다.
  $effect(() => {
    if (!sentinel) return;
    const io = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) loadMore();
      },
      { rootMargin: "400px" },
    );
    io.observe(sentinel);
    return () => io.disconnect();
  });
</script>

<svelte:window
  onkeydown={onKeydown}
  onpointerdown={(e) => {
    if (contextMenu && menuEl && e.target instanceof Node && !menuEl.contains(e.target)) {
      closeContextMenu();
    }
  }}
/>

<div class="relative flex h-screen flex-col">
  <header
    class="flex h-[52px] shrink-0 items-center gap-3 border-b border-divider pr-2.5 pl-4"
    data-tauri-drag-region
  >
    <Mark size={22} />
    <SearchField
      bind:value={finder.query}
      bind:input={searchInput}
      oninput={() => finder.changed()}
      onclear={clearSearch}
      onkeydown={onSearchKeydown}
    />
    <IconButton icon="settings" label={ko.openSettings} onclick={openSettingsWindow} />
  </header>

  <main class="relative min-h-0 flex-1">
    <!-- 빈 곳 끌기 = 사각형 고르기(마우스 전용). 키보드는 Ctrl+A·Shift+클릭으로 같은 일을 합니다. -->
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div
      bind:this={scroller}
      onscroll={closeContextMenu}
      onpointerdown={onScrollerPointerDown}
      onpointermove={onScrollerPointerMove}
      onpointerup={onScrollerPointerEnd}
      onpointercancel={onScrollerPointerEnd}
      class="relative h-full overflow-y-auto px-4 pt-3 pb-14"
    >
      {#if marquee}
        <!-- 사각형 고르기 상자 -->
        <div
          class="pointer-events-none absolute z-10 rounded-[3px] border border-tomato bg-tomato-soft/40"
          style="left: {marquee.x}px; top: {marquee.y}px; width: {marquee.w}px; height: {marquee.h}px;"
          aria-hidden="true"
        ></div>
      {/if}
      {#if results}
        {@const particle = subjectParticle(results.query)}
        {#if results.failed}
          <p class="m-0 text-xs text-tomato-text">{ko.search.failed}</p>
        {:else if results.items.length === 0}
          <div class="flex h-full flex-col items-center justify-center gap-3 text-center">
            <p class="m-0 text-text-muted">{ko.search.empty(results.query, particle)}</p>
            {#if progress}
              <OcrProgress done={progress.done} total={progress.total} />
            {/if}
          </div>
        {:else}
          <!-- 결과 줄: "**결제 완료**가 보이는 스크린샷 4개" + OCR 진행 (DESIGN.md §6-2) -->
          <div class="mb-3 flex min-h-[18px] items-center gap-2.5 text-xs text-text-muted">
            <p class="m-0 min-w-0 truncate" role="status">
              <strong class="font-bold text-text">{results.query}</strong>{ko.search.countTail(
                particle,
                results.items.length,
              )}
            </p>
            {#if progress}
              <span class="ml-auto"><OcrProgress done={progress.done} total={progress.total} /></span>
            {/if}
          </div>
          <div
            role="listbox"
            aria-label={ko.search.results}
            aria-orientation="vertical"
            class="-mx-1 grid grid-cols-3 gap-x-3 gap-y-3.5 px-1"
          >
            {#each results.items as shot (shot.id)}
              <ShotCard
                {shot}
                query={results.query}
                selected={shot.id === activeId}
                copied={shot.id === copiedId}
                tabbable={shot.id === tabbableId}
                picked={pickedSet.has(shot.id)}
                {picking}
                onselect={select}
                onpick={pick}
                oncopy={(id) => copy(id)}
                onactivate={editShot}
                ondrag={drag}
                oncontextmenu={openContextMenu}
              />
            {/each}
          </div>
        {/if}
      {:else if isEmpty}
        <div class="flex h-full flex-col items-center justify-center gap-3 text-center">
          <div class="flex items-center gap-2">
            <Mark size={28} />
            <span class="font-wordmark text-[26px] font-semibold tracking-[-0.02em]">catchup</span>
          </div>
          <p class="m-0 text-text-muted">{ko.emptyTitle}<br />{ko.emptyHint}</p>
        </div>
      {:else}
        {#if failed}
          <p class="m-0 mb-3 text-xs text-tomato-text">{ko.loadFailed}</p>
        {/if}
        <div role="listbox" aria-label={ko.shotList} aria-orientation="vertical">
          {#each groups as group (group.key)}
            <section
              role="group"
              aria-labelledby="day-{group.key}"
              class="-mx-1 mb-5 px-1 [contain-intrinsic-size:auto_400px] [content-visibility:auto]"
            >
              <!-- content-visibility는 paint를 섹션 상자로 자릅니다. 좌우 4px 여유로 선택 링(2+2px)을 살립니다. -->
              <h2 id="day-{group.key}" class="m-0 mb-2 flex items-baseline gap-2 text-[13px] font-bold">
                {group.label}
                {#if group.isToday}
                  <span class="text-xs font-normal text-text-muted">
                    {ko.freshToday(group.items.length)}
                  </span>
                {/if}
              </h2>
              <div class="grid grid-cols-4 gap-2.5">
                {#each group.items as shot (shot.id)}
                  <ShotCard
                    {shot}
                    selected={shot.id === activeId}
                    copied={shot.id === copiedId}
                    tabbable={shot.id === tabbableId}
                    picked={pickedSet.has(shot.id)}
                    {picking}
                    onselect={select}
                    onpick={pick}
                    oncopy={(id) => copy(id)}
                    onactivate={editShot}
                    ondrag={drag}
                    oncontextmenu={openContextMenu}
                  />
                {/each}
              </div>
            </section>
          {/each}
        </div>
        <div bind:this={sentinel} class="h-px"></div>
      {/if}
    </div>
    <!-- 아래 56px 페이드로 더 있음을 알립니다 (DESIGN.md §6-1). -->
    <div
      class="pointer-events-none absolute inset-x-0 bottom-0 h-14 bg-linear-to-t from-bg to-transparent"
    ></div>
  </main>

  <footer
    class="flex h-[38px] shrink-0 items-center gap-3 border-t border-divider px-4 text-xs whitespace-nowrap text-text-muted"
  >
    {#if picking}
      <span class="flex min-w-0 items-center gap-1.5 overflow-hidden" aria-live="polite">
        <span class="font-semibold text-tomato-text">{ko.picked(pickedVisible.length)}</span>
        <span aria-hidden="true">·</span>
        <kbd>Ctrl</kbd><kbd>C</kbd>
        {ko.hintCopyMany}
        <span aria-hidden="true">·</span>
        <kbd>Esc</kbd>
        {ko.hintUnpick}
      </span>
      <span class="ml-auto truncate">{ko.hintDragMany}</span>
    {:else}
      <span class="flex min-w-0 items-center gap-1.5 overflow-hidden">
        <kbd>Enter</kbd>
        {ko.hintCopy}
        <span aria-hidden="true">·</span>
        <kbd>Ctrl</kbd><kbd>C</kbd>
        {ko.hintCopyOriginal}
        <span aria-hidden="true">·</span>
        <kbd>Ctrl</kbd><kbd>Enter</kbd>
        {ko.hintReveal}
        <span aria-hidden="true">·</span>
        <kbd>Space</kbd>
        {ko.hintEdit}
        {#if searching}
          <span aria-hidden="true">·</span>
          <kbd>Esc</kbd>
          {ko.search.hintClear}
        {/if}
      </span>
      <!-- OCR 진행은 검색 중이면 결과 줄에, 아니면 여기(끌기 힌트 자리)에 둡니다. -->
      {#if progress && !searching}
        <span class="ml-auto"><OcrProgress done={progress.done} total={progress.total} /></span>
      {:else}
        <span class="ml-auto truncate" title={ko.hintPickHow}>{ko.hintDrag}</span>
      {/if}
    {/if}
  </footer>

  <Toast />

  {#if contextMenu}
    <div
      bind:this={menuEl}
      role={confirmingTrash ? "alertdialog" : "menu"}
      aria-label={confirmingTrash ? ko.menu.trashConfirmLabel : ko.menu.label}
      style="left: {contextMenu.x}px; top: {contextMenu.y}px;"
      class="fixed z-40 min-w-[180px] rounded-[6px] border border-border bg-surface p-1 shadow-md"
    >
      {#if confirmingTrash}
        <div class="flex w-[236px] flex-col gap-[10px] p-2">
          <p class="m-0 text-[13px] font-semibold text-text" aria-live="polite">
            {ko.menu.trashConfirm(trashTargets.length)}
          </p>
          <p class="m-0 text-[12px] text-text-muted">{ko.menu.trashConfirmHint}</p>
          <div class="flex justify-end gap-[8px]">
            <button
              bind:this={trashCancelButton}
              type="button"
              class="h-[28px] rounded-[6px] border border-border px-3 text-[13px] font-medium transition-colors duration-100 hover:bg-divider active:bg-border motion-reduce:transition-none"
              onclick={closeContextMenu}
            >
              {ko.menu.trashCancel}
            </button>
            <button
              type="button"
              class="h-[28px] rounded-[6px] bg-tomato px-3 text-[13px] font-bold whitespace-nowrap text-on-tomato transition-opacity duration-100 hover:opacity-90 active:opacity-80"
              onclick={confirmTrash}
            >
              {ko.menu.trashConfirmButton}
            </button>
          </div>
        </div>
      {:else}
      {#if picking}
        <button
          type="button"
          role="menuitem"
          class="flex w-full items-center justify-between gap-3 rounded-[4px] px-2.5 py-1.5 text-left text-[13px] font-semibold text-text transition-colors duration-75 hover:bg-divider"
          onclick={() => {
            closeContextMenu();
            void copyPicked();
          }}
        >
          <span>{ko.menu.copyPicked(pickedVisible.length)}</span>
          <span class="text-[11px] font-normal text-text-muted">Ctrl+C</span>
        </button>
        <div class="my-1 border-t border-divider" role="separator"></div>
      {/if}
      <button
        type="button"
        role="menuitem"
        class="flex w-full items-center justify-between gap-3 rounded-[4px] px-2.5 py-1.5 text-left text-[13px] text-text transition-colors duration-75 hover:bg-divider"
        onclick={() => runMenuAction(editShot)}
      >
        <span>{ko.menu.edit}</span>
        <span class="text-[11px] text-text-muted">Space</span>
      </button>
      <button
        type="button"
        role="menuitem"
        class="flex w-full items-center justify-between gap-3 rounded-[4px] px-2.5 py-1.5 text-left text-[13px] text-text transition-colors duration-75 hover:bg-divider"
        onclick={() => runMenuAction(copy)}
      >
        <span>{ko.menu.copyPng}</span>
        <span class="text-[11px] text-text-muted">Enter</span>
      </button>
      <button
        type="button"
        role="menuitem"
        class="flex w-full items-center justify-between gap-3 rounded-[4px] px-2.5 py-1.5 text-left text-[13px] text-text transition-colors duration-75 hover:bg-divider"
        onclick={() => runMenuAction(copyOriginalShot)}
      >
        <span>{ko.menu.copyOriginal}</span>
        <span class="text-[11px] text-text-muted">Ctrl+C</span>
      </button>
      <button
        type="button"
        role="menuitem"
        class="flex w-full items-center justify-between gap-3 rounded-[4px] px-2.5 py-1.5 text-left text-[13px] text-text transition-colors duration-75 hover:bg-divider"
        onclick={() => runMenuAction(copyShotTextItem)}
      >
        <span>{ko.menu.copyText}</span>
      </button>
      <button
        type="button"
        role="menuitem"
        class="flex w-full items-center justify-between gap-3 rounded-[4px] px-2.5 py-1.5 text-left text-[13px] text-text transition-colors duration-75 hover:bg-divider"
        onclick={() => runMenuAction(revealShot)}
      >
        <span>{ko.menu.reveal}</span>
        <span class="text-[11px] text-text-muted">Ctrl+Enter</span>
      </button>
      <div class="my-1 border-t border-divider" role="separator"></div>
      <button
        type="button"
        role="menuitem"
        class="flex w-full items-center justify-between gap-3 rounded-[4px] px-2.5 py-1.5 text-left text-[13px] text-text-muted transition-colors duration-75 hover:bg-divider hover:text-text"
        onclick={askTrash}
      >
        <span>{picking ? ko.menu.trashPicked(pickedVisible.length) : ko.menu.trash}</span>
      </button>
      {/if}
    </div>
  {/if}
</div>

<style>
  kbd {
    display: inline-flex;
    align-items: center;
    height: 18px;
    padding: 0 5px;
    border: 1px solid var(--border);
    border-radius: 4px;
    background: var(--surface);
    color: var(--text);
    font-family: inherit;
    font-size: 11px;
    line-height: 1;
  }
</style>
