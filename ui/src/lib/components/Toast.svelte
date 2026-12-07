<script lang="ts">
  // 창 하단 중앙에 한 번에 하나만 뜨는 토스트 (DESIGN.md §5, §7).
  import { toast } from "../toast.svelte";
  import Mark from "./Mark.svelte";
</script>

<div
  class="pointer-events-none absolute inset-x-0 bottom-[50px] z-20 flex justify-center px-4"
  role="status"
  aria-live="polite"
>
  {#key toast.current?.key}
    {#if toast.current}
      <div
        class="toast flex max-w-full items-center gap-2 rounded-full bg-toast-bg py-2 pr-4 pl-2.5 text-sm text-toast-text shadow-lg"
      >
        <Mark size={16} />
        <span class="truncate">{toast.current.message}</span>
      </div>
    {/if}
  {/key}
</div>

<style>
  /* 아래에서 8px 떠오르고 1.6초 뒤 사라집니다. 모션 줄이기면 opacity만. */
  .toast {
    animation:
      rise 160ms var(--ease-out),
      fade-out 120ms ease-in 1480ms forwards;
  }
  @keyframes rise {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
  }
  @keyframes fade-out {
    to {
      opacity: 0;
    }
  }
  @keyframes fade-in {
    from {
      opacity: 0;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .toast {
      animation-name: fade-in, fade-out;
    }
  }
</style>
