<script lang="ts">
  import { onMount } from "svelte";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { copyPng, hideGallery, listShots, openSettings, reveal, startDrag } from "../api";
  import { groupByDay, insertionIndex } from "../format";
  import { ko } from "../i18n/ko";
  import { press } from "../motion";
  import { nextId, type NavKey } from "../nav";
  import { showError, showToast } from "../toast.svelte";
  import { EVENTS, type IndexProgress, type ShotDto, type ShotRemoved } from "../types";
  import IconButton from "./IconButton.svelte";
  import Mark from "./Mark.svelte";
  import ShotCard from "./ShotCard.svelte";
  import Toast from "./Toast.svelte";

  const PAGE_SIZE = 60;
  /** Enter 복사 뒤 카드 누름(160ms)이 끝나고 창을 닫을 때까지 */
  const HIDE_AFTER_COPY_MS = 200;
  const NAV_KEYS = new Set<string>(["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"]);

  let shots = $state<ShotDto[]>([]);
  let cursor = $state<number | null>(null);
  let hasMore = $state(true);
  let loading = $state(false);
  let failed = $state(false);
  let progress = $state<IndexProgress | null>(null);
  let sentinel = $state<HTMLDivElement>();

  /** 선택된 카드. 처음에는 없고, ↓/→ 또는 클릭으로 고릅니다. */
  let selectedId = $state<number | null>(null);

  const groups = $derived(groupByDay(shots));
  const isEmpty = $derived(shots.length === 0 && !hasMore && !failed);
  // 로빙 tabindex: 선택된 카드, 없으면 첫 카드만 Tab으로 들어올 수 있습니다.
  const tabbableId = $derived(selectedId ?? shots[0]?.id ?? null);

  const cardEl = (id: number) => document.getElementById(`shot-${id}`);

  function select(id: number) {
    selectedId = id;
  }

  /** 키보드로 고른 카드에 포커스를 옮기고 보이게 스크롤합니다. */
  function selectAndReveal(id: number) {
    selectedId = id;
    const el = cardEl(id);
    if (!el) return;
    el.focus({ preventScroll: true });
    el.scrollIntoView({ block: "nearest" });
  }

  async function copy(id: number, hideAfter = false) {
    press(cardEl(id));
    try {
      await copyPng(id);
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

  async function drag(id: number) {
    try {
      await startDrag(id);
    } catch (err) {
      showError(err);
    }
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

  // DESIGN.md §8. Esc(창 닫기)는 App이 받습니다.
  // TODO(M3): 글자 입력 → 검색창, 검색창에서 ↓ → 그리드. TODO(M3+): Space 미리보기, Ctrl+C 원본 복사.
  function onKeydown(e: KeyboardEvent) {
    if (e.defaultPrevented || e.isComposing || e.altKey || e.metaKey || isEditable(e.target)) return;
    if (NAV_KEYS.has(e.key) && !e.ctrlKey && !e.shiftKey) {
      const id = nextId(groups, selectedId, e.key as NavKey);
      e.preventDefault();
      if (id !== null) selectAndReveal(id);
      return;
    }
    if (e.key === "Enter" && !e.shiftKey && selectedId !== null && !isHeaderButton(e.target)) {
      e.preventDefault();
      if (e.repeat) return;
      if (e.ctrlKey) revealShot(selectedId);
      else copy(selectedId, true);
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
      listen<ShotDto>(EVENTS.shotUpdated, (e) => upsert(e.payload)),
      listen<ShotRemoved>(EVENTS.shotRemoved, (e) => {
        shots = shots.filter((s) => s.id !== e.payload.id);
        if (selectedId === e.payload.id) selectedId = null;
      }),
      listen<IndexProgress>(EVENTS.indexProgress, (e) => {
        progress = e.payload.done < e.payload.total ? e.payload : null;
      }),
    ];
    loadMore();
    return () => unlisten.forEach((p) => p.then((off) => off()));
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

<svelte:window onkeydown={onKeydown} />

<div class="relative flex h-screen flex-col">
  <header
    class="flex h-[50px] shrink-0 items-center gap-2.5 border-b border-divider pr-2.5 pl-4"
    data-tauri-drag-region
  >
    <Mark size={22} />
    <span class="flex-1" data-tauri-drag-region></span>
    {#if progress}
      <span class="text-xs text-text-muted tabular-nums">
        {ko.indexing(progress.done, progress.total)}
      </span>
    {/if}
    <IconButton icon="settings" label={ko.openSettings} onclick={openSettingsWindow} />
  </header>

  <main class="relative min-h-0 flex-1">
    <div class="h-full overflow-y-auto px-4 pt-3 pb-14">
      {#if isEmpty}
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
                    selected={shot.id === selectedId}
                    tabbable={shot.id === tabbableId}
                    onselect={select}
                    oncopy={(id) => copy(id)}
                    onactivate={(id) => copy(id)}
                    ondrag={drag}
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
    <span class="flex min-w-0 items-center gap-1.5 overflow-hidden">
      <kbd>Enter</kbd>
      {ko.hintCopy}
      <span aria-hidden="true">·</span>
      <kbd>Ctrl</kbd><kbd>Enter</kbd>
      {ko.hintReveal}
      <!-- TODO(M3+): Space 미리보기 힌트는 미리보기를 만들 때 넣습니다. -->
    </span>
    <span class="ml-auto truncate">{ko.hintDrag}</span>
  </footer>

  <Toast />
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
