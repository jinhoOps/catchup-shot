<script lang="ts">
  import { thumbUrl } from "../api";
  import { dayTimeLabel, resolution, timeLabel } from "../format";
  import { ko } from "../i18n/ko";
  import { highlight } from "../search/text";
  import type { ShotDto } from "../types";

  /** 버튼을 누른 채 이만큼 움직이면 끌기로 봅니다. */
  const DRAG_THRESHOLD_PX = 4;

  let {
    shot,
    selected = false,
    tabbable = false,
    query = null,
    onselect,
    oncopy,
    onactivate,
    ondrag,
  }: {
    shot: ShotDto;
    /** 선택 링과 굵은 시간 표시 */
    selected?: boolean;
    /** 로빙 tabindex: 목록에서 Tab으로 들어올 카드 하나만 true */
    tabbable?: boolean;
    /**
     * 검색 결과 카드일 때의 검색어. 있으면 날짜 그룹이 없으므로 시간 앞에 날짜를 붙이고,
     * 둘째 줄에 OCR 일치 문구(`shot.snippet`)를 일치 부분 강조와 함께 보여 줍니다 (DESIGN.md §6-2).
     */
    query?: string | null;
    onselect: (id: number) => void;
    /** 복사 버튼(hover)을 눌렀을 때 */
    oncopy: (id: number) => void;
    /** 카드를 클릭했을 때(끌기가 아니었을 때). 갤러리는 PNG 복사를 하고 창은 그대로 둡니다. */
    onactivate: (id: number) => void;
    /** 끌기를 시작합니다. 놓거나 취소할 때까지 pending인 Promise를 돌려줍니다. */
    ondrag: (id: number) => Promise<void>;
  } = $props();

  const src = $derived(shot.thumbPath ? thumbUrl(shot.thumbPath) : null);
  const time = $derived(query === null ? timeLabel(shot.createdAt) : dayTimeLabel(shot.createdAt));
  const size = $derived(resolution(shot));
  const segments = $derived(query !== null && shot.snippet ? highlight(shot.snippet, query) : []);
  const label = $derived(
    ko.shotLabel(shot.fileName, time, size) + (query !== null && shot.snippet ? `, ${shot.snippet}` : ""),
  );

  let dragging = $state(false);
  let origin: { x: number; y: number; pointerId: number } | null = null;
  // 끌기로 끝난 제스처 뒤에 따라오는 click은 선택으로 치지 않습니다.
  let suppressClick = false;

  function onpointerdown(e: PointerEvent) {
    if (e.button !== 0 || dragging) return;
    // 글자 선택과 mousedown 포커스(=선택)를 막습니다. 선택은 끌기가 아니었을 때 click에서 합니다.
    e.preventDefault();
    origin = { x: e.clientX, y: e.clientY, pointerId: e.pointerId };
    suppressClick = false;
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
  }

  function onpointermove(e: PointerEvent) {
    if (!origin || e.pointerId !== origin.pointerId) return;
    if ((e.buttons & 1) === 0) {
      origin = null;
      return;
    }
    const dx = e.clientX - origin.x;
    const dy = e.clientY - origin.y;
    if (dx * dx + dy * dy <= DRAG_THRESHOLD_PX * DRAG_THRESHOLD_PX) return;
    const el = e.currentTarget as HTMLElement;
    if (el.hasPointerCapture(e.pointerId)) el.releasePointerCapture(e.pointerId);
    origin = null;
    suppressClick = true;
    dragging = true;
    ondrag(shot.id).finally(() => (dragging = false));
  }

  function onpointerend() {
    origin = null;
  }

  function onclick(e: MouseEvent) {
    if (suppressClick) {
      suppressClick = false;
      return;
    }
    (e.currentTarget as HTMLElement).focus({ preventScroll: true });
    onselect(shot.id);
    // 더블클릭의 두 번째 click(detail 2)으로 한 번 더 복사하지 않습니다.
    if (e.detail <= 1) onactivate(shot.id);
  }

  function onCopyClick(e: MouseEvent) {
    e.stopPropagation();
    onselect(shot.id);
    oncopy(shot.id);
  }
</script>

<!-- 키보드 조작(화살표, Enter)은 Gallery가 창 전체에서 받습니다(로빙 tabindex). -->
<!-- svelte-ignore a11y_click_events_have_key_events -->
<div
  id="shot-{shot.id}"
  role="option"
  aria-selected={selected}
  aria-label={label}
  tabindex={tabbable ? 0 : -1}
  title={shot.fileName}
  class="group min-w-0 scroll-mt-3 scroll-mb-16 outline-none select-none"
  class:opacity-50={dragging}
  {onpointerdown}
  {onpointermove}
  onpointerup={onpointerend}
  onpointercancel={onpointerend}
  {onclick}
  onfocus={() => onselect(shot.id)}
>
  <!-- 선택 링: 썸네일 바깥 2px 간격에 2px Tomato (DESIGN.md §6-1). 포커스 링도 이것으로 보입니다. -->
  <div
    class={[
      "relative aspect-[16/10] overflow-hidden rounded-lg border border-border bg-surface",
      "outline-2 outline-offset-2",
      selected ? "outline-tomato" : "outline-transparent",
    ]}
  >
    {#if src}
      <img
        {src}
        alt=""
        loading="lazy"
        decoding="async"
        draggable="false"
        class="pointer-events-none size-full object-cover"
      />
    {:else}
      <div class="size-full animate-pulse bg-divider" role="img" aria-label={ko.thumbLoading}></div>
    {/if}

    <!-- hover: --surface 위 4% 어둡게 (DESIGN.md §7) -->
    <div
      class="pointer-events-none absolute inset-0 bg-text/4 opacity-0 transition-opacity duration-100 group-hover:opacity-100"
    ></div>

    {#if shot.isNew}
      <!-- 새 항목 배지: 흰 원(접시) 위 토마토 점 16px. 마크가 아닙니다 (DESIGN.md §1-2, §6-1). -->
      <span
        class="absolute top-1.5 left-1.5 grid size-4 place-items-center rounded-full bg-plate"
        title={ko.newBadge}
      >
        <svg width="12" height="12" viewBox="0 0 24 24" aria-hidden="true">
          <circle cx="12" cy="12" r="7.5" fill="var(--tomato)" />
        </svg>
      </span>
    {/if}

    <!-- 마우스 전용 빠른 복사. 키보드는 Enter로 같은 일을 합니다. -->
    <button
      type="button"
      tabindex="-1"
      aria-hidden="true"
      title={ko.copyButton}
      class={[
        "absolute top-1.5 right-1.5 grid size-7 place-items-center rounded-md border border-border bg-surface text-text",
        "transition-opacity duration-100 hover:bg-divider active:bg-border",
        selected ? "opacity-100" : "opacity-0 group-hover:opacity-100",
      ]}
      onpointerdown={(e) => e.stopPropagation()}
      onclick={onCopyClick}
    >
      <!-- lucide "copy" (stroke 1.75) -->
      <svg
        width="16"
        height="16"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        stroke-width="1.75"
        stroke-linecap="round"
        stroke-linejoin="round"
        aria-hidden="true"
      >
        <rect width="14" height="14" x="8" y="8" rx="2" ry="2" />
        <path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2" />
      </svg>
    </button>
  </div>
  <!-- 좁은 창(150% 배율)에서는 해상도를 말줄임하고 시간은 한 줄로 둡니다. -->
  <div class="mt-1.5 flex justify-between gap-2 text-xs whitespace-nowrap text-text-muted tabular-nums">
    <span class={["shrink-0", selected && "font-bold text-tomato-text"]}>{time}</span>
    <span class="min-w-0 truncate">{size}</span>
  </div>
  {#if query !== null}
    <!-- 일치 문구 한 줄. 없으면 빈 줄로 높이를 맞춰 줄이 어긋나지 않게 합니다. -->
    <p class="m-0 mt-0.5 truncate text-xs leading-[18px] text-text-muted" aria-hidden="true">
      {#each segments as seg, i (i)}{#if seg.hit}<mark class="rounded-[3px] bg-tomato-soft px-px text-text"
            >{seg.text}</mark
          >{:else}{seg.text}{/if}{:else}&nbsp;{/each}
    </p>
  {/if}
</div>
