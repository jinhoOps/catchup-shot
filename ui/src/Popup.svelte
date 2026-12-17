<script lang="ts">
  // 미니 팝업(DESIGN.md §6-3): 기본은 작은 토마토 접시 알약(232 × 66), 설정에 따라 썸네일 미리보기(300 × 238).
  // 끌기 → 파일 드래그 아웃, 클릭 → 간단 편집 창, [복사] 버튼 → PNG/파일 복사.
  // 닫기: 5초(포인터가 위에 있으면 멈춤) / 끌기 끝 / 복사 후 / Esc / 포커스를 얻었다가 잃음.
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { onMount } from "svelte";
  import { copyPng, getSettings, listShots, openEditor, startDrag, thumbUrl } from "./lib/api";
  import Icon from "./lib/components/Icon.svelte";
  import { resolution } from "./lib/format";
  import { ko } from "./lib/i18n/ko";
  import { press } from "./lib/motion";
  import { Countdown } from "./lib/popup/countdown";
  import { isNewer, relativeTime } from "./lib/popup/relative";
  import TomatoPlate from "./lib/popup/TomatoPlate.svelte";
  import { EVENTS, type ShotDto, type ShotRemoved } from "./lib/types";

  /** 이만큼 지나면 닫습니다(포인터가 위에 있는 동안은 멈춤). */
  const AUTO_CLOSE_MS = 5000;
  /** "복사했어요"를 보여 준 뒤 닫기까지. */
  const COPIED_CLOSE_MS = 600;
  /** 닫기 fade (DESIGN.md §5). */
  const CLOSE_FADE_MS = 120;
  /** 버튼을 누른 채 이만큼 움직이면 끌기로 봅니다(ShotCard와 같음). */
  const DRAG_THRESHOLD_PX = 4;

  const urlMode = new URLSearchParams(location.search).get("mode");
  let mode = $state<"compact" | "thumbnail">(urlMode === "thumbnail" ? "thumbnail" : "compact");
  let shot = $state<ShotDto | null>(null);
  let dropSeq = $state(0);
  let copyState = $state<"idle" | "busy" | "done">("idle");
  let error = $state<string | null>(null);
  let dragging = $state(false);
  let closing = $state(false);
  /** 상대 시간("방금 전")을 갱신하기 위한 현재 시각. */
  let now = $state(Date.now());

  const src = $derived(shot?.thumbPath ? thumbUrl(shot.thumbPath, shot.contentRev) : null);
  const meta = $derived(
    shot
      ? [relativeTime(shot.createdAt, now), resolution(shot), ko.popup.dragHint].filter(Boolean).join(" · ")
      : "",
  );

  const countdown = new Countdown(AUTO_CLOSE_MS, () => close());
  let pressTarget: HTMLElement | undefined = $state();
  let focusedOnce = false;

  function close() {
    if (closing) return;
    closing = true;
    countdown.stop();
    setTimeout(() => {
      getCurrentWindow()
        .close()
        .catch((err) => console.error("popup close failed", err));
    }, CLOSE_FADE_MS);
  }

  /** 더 최신 스크린샷이 들어오면 그걸 보여 주고 타이머를 다시 시작합니다. 백필(옛 파일)은 무시합니다. */
  function showShot(next: ShotDto) {
    if (closing || (shot && !isNewer(next, shot))) return;
    if (shot?.id !== next.id) dropSeq += 1;
    shot = next;
    now = Date.now();
    error = null;
    if (copyState === "done") return; // 곧 닫힘
    copyState = "idle";
    countdown.restart();
  }

  async function copy(e?: MouseEvent) {
    e?.stopPropagation();
    if (!shot || copyState !== "idle" || closing) return;
    press(pressTarget ?? null);
    copyState = "busy";
    error = null;
    countdown.hold("copy");
    try {
      await copyPng(shot.id);
      copyState = "done";
      setTimeout(close, COPIED_CLOSE_MS);
    } catch (err) {
      console.error("copy_png failed", err);
      copyState = "idle";
      error = ko.popup.copyFailed;
      countdown.release("copy");
    }
  }

  // --- 끌기: ShotCard.svelte와 같은 방식 (누른 채 4px 넘게 움직이면 start_drag) ---
  let origin: { x: number; y: number; pointerId: number } | null = null;
  let suppressClick = false;

  function onpointerdown(e: PointerEvent) {
    if (e.button !== 0 || dragging || !shot) return;
    e.preventDefault();
    origin = { x: e.clientX, y: e.clientY, pointerId: e.pointerId };
    suppressClick = false;
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
  }

  function onpointermove(e: PointerEvent) {
    if (!origin || e.pointerId !== origin.pointerId || !shot) return;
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
    error = null;
    countdown.hold("drag");
    startDrag(shot.id)
      .then(close)
      .catch((err) => {
        console.error("start_drag failed", err);
        error = ko.popup.dragFailed;
        dragging = false;
        countdown.release("drag");
      });
  }

  function onpointerend() {
    origin = null;
  }

  function edit() {
    if (!shot || closing) return;
    countdown.hold("edit");
    openEditor(shot.id)
      .then(close)
      .catch((err) => {
        console.error("open_editor failed", err);
        error = ko.commandFailed;
        countdown.release("edit");
      });
  }

  function onThumbClick() {
    if (suppressClick) {
      suppressClick = false;
      return;
    }
    edit();
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key === "Escape") close();
  }

  onMount(() => {
    countdown.restart();
    if (!urlMode) {
      getSettings()
        .then((s) => {
          mode = s.miniPopupThumbnail ? "thumbnail" : "compact";
        })
        .catch(() => undefined);
    }
    listShots(null, 1)
      .then((page) => {
        const latest = page.items[0];
        if (latest) showShot(latest);
        else if (!shot) close();
      })
      .catch((err) => {
        console.error("list_shots failed", err);
        if (!shot) close();
      });

    const tick = setInterval(() => (now = Date.now()), 15_000);
    const unlisten: Promise<UnlistenFn>[] = [
      listen<ShotDto>(EVENTS.shotNew, (e) => showShot(e.payload)),
      listen<ShotDto>(EVENTS.shotUpdated, (e) => {
        if (e.payload.id === shot?.id) shot = e.payload;
      }),
      listen<ShotRemoved>(EVENTS.shotRemoved, (e) => {
        if (e.payload.id === shot?.id) close();
      }),
      // 처음에는 포커스 없이 뜹니다. 사용자가 눌러서 포커스를 얻은 뒤에 잃으면 닫습니다.
      // 끌기 중에는 끌기가 끝날 때 어차피 닫히므로 창을 건드리지 않습니다.
      getCurrentWindow().onFocusChanged(({ payload: focused }) => {
        if (focused) focusedOnce = true;
        else if (focusedOnce && !dragging) close();
      }),
    ];
    return () => {
      countdown.stop();
      clearInterval(tick);
      unlisten.forEach((p) => p.then((off) => off()));
    };
  });
</script>

<svelte:window {onkeydown} />

{#if mode === "compact"}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <div
    bind:this={pressTarget}
    class={[
      "window-enter group flex h-screen cursor-grab items-center gap-2 overflow-hidden rounded-[8px] border border-border bg-bg px-2.5",
      "transition-opacity duration-[120ms] select-none",
      closing && "opacity-0",
      dragging && "opacity-70",
    ]}
    role="button"
    tabindex="-1"
    aria-label={ko.popup.thumbLabel}
    title={shot?.fileName}
    onpointerenter={() => countdown.hold("hover")}
    onpointerleave={() => countdown.release("hover")}
    {onpointerdown}
    {onpointermove}
    onpointerup={onpointerend}
    onpointercancel={onpointerend}
    onclick={onThumbClick}
  >
    <TomatoPlate size={40} {dropSeq} {dragging} />
    <div class="min-w-0 flex-1">
      <p class="m-0 truncate text-[13px] leading-[17px] font-bold">{ko.popup.compactTitle}</p>
      <p
        class={[
          "m-0 mt-[1px] truncate text-[11px] leading-[15px]",
          error ? "text-tomato-text" : "text-text-muted",
        ]}
        aria-live="polite"
      >
        {error ?? ko.popup.compactHint}
      </p>
    </div>
    <button
      type="button"
      title={ko.popup.copy}
      aria-label={ko.popup.copy}
      class="grid size-[28px] shrink-0 place-items-center rounded-[6px] bg-tomato text-on-tomato transition-opacity duration-100 hover:opacity-90 active:opacity-80 disabled:cursor-default disabled:opacity-50"
      disabled={!shot || copyState !== "idle"}
      onpointerdown={(e) => e.stopPropagation()}
      onclick={copy}
    >
      <Icon name={copyState === "done" ? "check" : "copy"} size={14} />
    </button>
  </div>
{:else}
  <div
    class={[
      "window-enter flex h-screen flex-col gap-2 overflow-hidden rounded-[8px] border border-border bg-bg p-2.5",
      "transition-opacity duration-[120ms]",
      closing && "opacity-0",
    ]}
    role="dialog"
    aria-label={ko.popup.title}
    tabindex="-1"
    onpointerenter={() => countdown.hold("hover")}
    onpointerleave={() => countdown.release("hover")}
  >
    <!-- 썸네일 전체가 드래그 핸들. 원본 비율을 유지해 잘리지 않게 보여 줍니다. -->
    <!-- svelte-ignore a11y_click_events_have_key_events -->
    <div
      bind:this={pressTarget}
      role="button"
      tabindex="-1"
      aria-label={ko.popup.thumbLabel}
      title={shot?.fileName}
      class="group relative grid aspect-[16/10] w-full shrink-0 cursor-grab place-items-center overflow-hidden rounded-[6px] border border-border bg-divider/55 p-1"
      class:opacity-50={dragging}
      {onpointerdown}
      {onpointermove}
      onpointerup={onpointerend}
      onpointercancel={onpointerend}
      onclick={onThumbClick}
    >
      {#if src}
        <img
          {src}
          alt=""
          decoding="async"
          draggable="false"
          class="pointer-events-none max-h-full max-w-full rounded-[4px] object-contain shadow-2xs"
        />
      {:else}
        <div class="size-full animate-pulse rounded-[4px] bg-divider" role="img" aria-label={ko.thumbLoading}></div>
      {/if}
      <!-- hover: --surface 위 4% 어둡게 (DESIGN.md §7) -->
      <div
        class="pointer-events-none absolute inset-0 bg-text/4 opacity-0 transition-opacity duration-100 group-hover:opacity-100"
      ></div>
    </div>

    <div class="flex min-h-0 items-center gap-2">
      <TomatoPlate size={22} {dropSeq} {dragging} />
      <div class="min-w-0 flex-1">
        <p class="m-0 truncate text-[13px] leading-[18px] font-bold">{ko.popup.title}</p>
        <p
          class={["m-0 truncate text-xs leading-4 tabular-nums", error ? "text-tomato-text" : "text-text-muted"]}
          aria-live="polite"
        >
          {error ?? meta}
        </p>
      </div>
      <button
        type="button"
        class={[
          "h-[30px] min-w-14 shrink-0 rounded-[6px] bg-tomato px-3 text-[13px] font-bold whitespace-nowrap text-on-tomato",
          "transition-opacity duration-100 hover:opacity-90 active:opacity-80 disabled:cursor-default",
        ]}
        disabled={!shot || copyState !== "idle"}
        onclick={copy}
      >
        {copyState === "done" ? ko.popup.copied : ko.popup.copy}
      </button>
    </div>
  </div>
{/if}

<style>
  /* 창 열기: fade + 8px 위로 160ms (DESIGN.md §5). 모션 줄이기면 opacity만. */
  .window-enter {
    animation: enter 160ms var(--ease-out);
  }
  @keyframes enter {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .window-enter {
      animation-name: fade;
    }
    @keyframes fade {
      from {
        opacity: 0;
      }
    }
  }
</style>
