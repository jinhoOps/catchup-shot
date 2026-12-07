<script lang="ts">
  import { onMount } from "svelte";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { listShots } from "../api";
  import { groupByDay, insertionIndex } from "../format";
  import { ko } from "../i18n/ko";
  import { EVENTS, type IndexProgress, type ShotDto, type ShotRemoved } from "../types";
  import Mark from "./Mark.svelte";
  import ShotCard from "./ShotCard.svelte";

  const PAGE_SIZE = 60;

  let shots = $state<ShotDto[]>([]);
  let cursor = $state<number | null>(null);
  let hasMore = $state(true);
  let loading = $state(false);
  let failed = $state(false);
  let progress = $state<IndexProgress | null>(null);
  let sentinel = $state<HTMLDivElement>();

  const groups = $derived(groupByDay(shots));
  const isEmpty = $derived(shots.length === 0 && !hasMore && !failed);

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

<div class="flex h-screen flex-col">
  <header
    class="flex h-[50px] shrink-0 items-center gap-2.5 border-b border-divider px-4"
    data-tauri-drag-region
  >
    <Mark size={22} />
    <span class="flex-1" data-tauri-drag-region></span>
    {#if progress}
      <span class="text-xs text-text-muted tabular-nums">
        {ko.indexing(progress.done, progress.total)}
      </span>
    {/if}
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
        {#each groups as group (group.key)}
          <section class="mb-5 [contain-intrinsic-size:auto_400px] [content-visibility:auto]">
            <h2 class="m-0 mb-2 flex items-baseline gap-2 text-[13px] font-bold">
              {group.label}
              {#if group.isToday}
                <span class="text-xs font-normal text-text-muted">
                  {ko.freshToday(group.items.length)}
                </span>
              {/if}
            </h2>
            <div class="grid grid-cols-4 gap-2.5">
              {#each group.items as shot (shot.id)}
                <ShotCard {shot} />
              {/each}
            </div>
          </section>
        {/each}
        <div bind:this={sentinel} class="h-px"></div>
      {/if}
    </div>
    <!-- 아래 56px 페이드로 더 있음을 알립니다 (DESIGN.md §6-1). -->
    <div
      class="pointer-events-none absolute inset-x-0 bottom-0 h-14 bg-linear-to-t from-bg to-transparent"
    ></div>
  </main>
</div>
