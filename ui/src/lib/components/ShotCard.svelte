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
    picked = false,
    picking = false,
    tabbable = false,
    copied = false,
    query = null,
    onselect,
    onpick,
    oncopy,
    onactivate,
    ondrag,
    oncontextmenu,
  }: {
    shot: ShotDto;
    /** 선택 링과 굵은 시간 표시 */
    selected?: boolean;
    /** Ctrl/Shift+클릭으로 여러 장 중 하나로 고름. 선택 링과 체크 배지를 보여 줍니다. */
    picked?: boolean;
    /** 목록에서 한 장이라도 골랐음. 모든 카드에 고르기 동그라미를 늘 보입니다(평소엔 hover 때만). */
    picking?: boolean;
    /** 로빙 tabindex: 목록에서 Tab으로 들어올 카드 하나만 true */
    tabbable?: boolean;
    /** 방금 복사함. 복사 버튼을 잠깐 체크 표시로 바꿉니다. */
    copied?: boolean;
    /**
     * 검색 결과 카드일 때의 검색어. 있으면 날짜 그룹이 없으므로 시간 앞에 날짜를 붙이고,
     * 둘째 줄에 OCR 일치 문구(`shot.snippet`)를 일치 부분 강조와 함께 보여 줍니다 (DESIGN.md §6-2).
     */
    query?: string | null;
    onselect: (id: number) => void;
    /**
     * 카드를 클릭했을 때(끌기가 아니었을 때). Ctrl·Shift로 여러 장을 고릅니다.
     * 고르기 동그라미를 누르면 `toggle`로 이 카드만 넣고 뺍니다.
     */
    onpick: (id: number, mods: { ctrl: boolean; shift: boolean; toggle?: boolean }) => void;
    /** 복사 버튼(hover)을 눌렀을 때 */
    oncopy: (id: number) => void;
    /** 카드를 더블 클릭했을 때(끌기가 아니었을 때). 뷰어·편집 창을 엽니다. */
    onactivate: (id: number) => void;
    /** 끌기를 시작합니다. 놓거나 취소할 때까지 pending인 Promise를 돌려줍니다. */
    ondrag: (id: number) => Promise<void>;
    /** 우클릭 메뉴를 열 때 */
    oncontextmenu?: (id: number, e: MouseEvent) => void;
  } = $props();

  const src = $derived(shot.thumbPath ? thumbUrl(shot.thumbPath, shot.contentRev) : null);
  const time = $derived(query === null ? timeLabel(shot.createdAt) : dayTimeLabel(shot.createdAt));
  const size = $derived(resolution(shot));
  const segments = $derived(query !== null && shot.snippet ? highlight(shot.snippet, query) : []);
  const label = $derived(
    ko.shotLabel(shot.fileName, time, size) +
      (shot.colorProfile ? `, ${ko.colorProfileBadge}` : "") +
      (query !== null && shot.snippet ? `, ${shot.snippet}` : ""),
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
    // 포커스(=선택 이동)보다 먼저 고릅니다. Ctrl+클릭은 지금 선택된 카드를 함께 고르는데, 포커스를 먼저
    // 옮기면 그 카드가 이 카드로 바뀌어 버립니다.
    onpick(shot.id, { ctrl: e.ctrlKey, shift: e.shiftKey });
    (e.currentTarget as HTMLElement).focus({ preventScroll: true });
  }

  function ondblclick(e: MouseEvent) {
    if (suppressClick || dragging) {
      suppressClick = false;
      return;
    }
    (e.currentTarget as HTMLElement).focus({ preventScroll: true });
    onselect(shot.id);
    onactivate(shot.id);
  }

  function onPickClick(e: MouseEvent) {
    e.stopPropagation();
    onpick(shot.id, { ctrl: false, shift: e.shiftKey, toggle: !e.shiftKey });
  }

  function onCopyClick(e: MouseEvent) {
    e.stopPropagation();
    onselect(shot.id);
    oncopy(shot.id);
  }

  function onContextMenu(e: MouseEvent) {
    e.preventDefault();
    (e.currentTarget as HTMLElement).focus({ preventScroll: true });
    onselect(shot.id);
    oncontextmenu?.(shot.id, e);
  }
</script>

<!-- 키보드 조작(화살표, Enter)은 Gallery가 창 전체에서 받습니다(로빙 tabindex). -->
<!-- svelte-ignore a11y_click_events_have_key_events -->
<div
  id="shot-{shot.id}"
  role="option"
  aria-selected={selected || picked}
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
  {ondblclick}
  oncontextmenu={onContextMenu}
  onfocus={() => onselect(shot.id)}
>
  <!-- 선택 링: 타일 바깥 2px 간격에 2px Tomato (DESIGN.md §6-1). 일정 영역 안에 원본 비율을 그대로 담습니다. -->
  <div
    class={[
      "relative grid aspect-[16/10] place-items-center overflow-hidden rounded-[6px] border border-border bg-divider/55 p-1",
      "outline-2 outline-offset-2",
      selected || picked ? "outline-tomato" : "outline-transparent",
    ]}
  >
    {#if src}
      <img
        {src}
        alt=""
        loading="lazy"
        decoding="async"
        draggable="false"
        class="pointer-events-none max-h-full max-w-full rounded-[4px] object-contain shadow-xs"
      />
    {:else}
      <div class="size-full animate-pulse rounded-[4px] bg-divider" role="img" aria-label={ko.thumbLoading}></div>
    {/if}

    <!-- 고르기 동그라미(왼쪽 위). 평소엔 hover 때만, 한 장이라도 골랐으면 모든 카드에 보입니다. 마우스 전용이고
         키보드는 Ctrl·Shift+화살표 대신 Ctrl+A·Ctrl/Shift+클릭으로 고릅니다. -->
    <button
      type="button"
      tabindex="-1"
      aria-hidden="true"
      title={picked ? ko.hintUnpick : ko.pickToggle}
      class={[
        "absolute top-1 left-1 z-10 grid size-7 place-items-center rounded-full transition-opacity duration-100 motion-reduce:transition-none",
        picked || picking ? "opacity-100" : "opacity-0 group-hover:opacity-100",
      ]}
      onpointerdown={(e) => e.stopPropagation()}
      onclick={onPickClick}
      ondblclick={(e) => e.stopPropagation()}
    >
      <span
        class={[
          "grid size-5 place-items-center rounded-full border-2 shadow-xs transition-colors duration-100",
          picked
            ? "border-tomato bg-tomato text-on-tomato"
            : "border-surface bg-text/25 text-transparent hover:bg-text/40",
        ]}
      >
        <!-- lucide "check" -->
        <svg
          width="12"
          height="12"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          stroke-width="3"
          stroke-linecap="round"
          stroke-linejoin="round"
        >
          <path d="M20 6 9 17l-5-5" />
        </svg>
      </span>
    </button>

    <!-- hover: --surface 위 4% 어둡게 (DESIGN.md §7) -->
    <div
      class="pointer-events-none absolute inset-0 bg-text/4 opacity-0 transition-opacity duration-100 group-hover:opacity-100"
    ></div>

    <!-- 평소에는 가리지 않고 hover·선택 시에만 영역 구석에 연하게 해상도를 띄웁니다. -->
    {#if size}
      <span
        class={[
          "pointer-events-none absolute bottom-1 left-1 rounded-[4px] bg-surface/80 px-1.5 py-[2px] text-[10px] leading-none text-text-muted/85 tabular-nums backdrop-blur-[2px]",
          "transition-opacity duration-100 motion-reduce:transition-none",
          selected ? "opacity-85" : "opacity-0 group-hover:opacity-85",
        ]}
        aria-hidden="true"
      >
        {size}
      </span>
    {/if}

    {#if shot.colorProfile}
      <!-- 색 프로필(ICC 등)이 든 PNG: 오른쪽 아래에 늘 보이는 작은 표시. WebP 변환에서 빠지는 이유이기도 합니다. -->
      <span
        class="absolute right-1 bottom-1 rounded-[4px] border border-border bg-surface/85 px-1 py-[2px] text-[9px] leading-none font-semibold tracking-[0.04em] text-text-muted backdrop-blur-[2px]"
        title={ko.colorProfileTitle}
      >
        {ko.colorProfileBadge}
      </span>
    {/if}

    <!-- 마우스 전용 빠른 복사. 키보드는 Enter로 같은 일을 합니다. -->
    <button
      type="button"
      tabindex="-1"
      aria-hidden="true"
      title={ko.copyButton}
      class={[
        "absolute top-1.5 right-1.5 grid size-7 place-items-center rounded-[4px] border transition-[opacity,background-color,color] duration-100",
        copied
          ? "border-tomato bg-tomato-soft text-tomato-text"
          : "border-border bg-surface text-text hover:bg-divider active:bg-border",
        selected || copied ? "opacity-100" : "opacity-0 group-hover:opacity-100",
      ]}
      onpointerdown={(e) => e.stopPropagation()}
      onclick={onCopyClick}
      ondblclick={(e) => e.stopPropagation()}
    >
      {#if copied}
        <!-- lucide "check" (stroke 1.75) -->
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
          <path d="M20 6 9 17l-5-5" />
        </svg>
      {:else}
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
      {/if}
    </button>
  </div>
  {#if query !== null}
    <!-- 검색일 때만 일치 문구 한 줄. 없으면 빈 줄로 높이를 맞춰 줄이 어긋나지 않게 합니다. -->
    <p class="m-0 mt-1 truncate text-xs leading-[18px] text-text-muted" aria-hidden="true">
      {#each segments as seg, i (i)}{#if seg.hit}<mark class="rounded-[3px] bg-tomato-soft px-px text-text"
            >{seg.text}</mark
          >{:else}{seg.text}{/if}{:else}&nbsp;{/each}
    </p>
  {/if}
</div>
