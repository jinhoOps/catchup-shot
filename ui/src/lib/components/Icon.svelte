<script lang="ts" module>
  /** 쓰는 lucide 아이콘만 옮겨 둡니다(의존성 없이 인라인 SVG). */
  export type IconName = "settings" | "x" | "plus" | "chevron-down";
</script>

<script lang="ts">
  // DESIGN.md §5: 16~18px 선 아이콘, stroke 1.75.
  let { name, size = 16 }: { name: IconName; size?: number } = $props();
</script>

<svg
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill="none"
  stroke="currentColor"
  stroke-width="1.75"
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
  class="shrink-0"
>
  {#if name === "settings"}
    <path
      d="M9.671 4.136a2.34 2.34 0 0 1 4.659 0 2.34 2.34 0 0 0 3.319 1.915 2.34 2.34 0 0 1 2.33 4.033 2.34 2.34 0 0 0 0 3.831 2.34 2.34 0 0 1-2.33 4.033 2.34 2.34 0 0 0-3.319 1.915 2.34 2.34 0 0 1-4.659 0 2.34 2.34 0 0 0-3.32-1.915 2.34 2.34 0 0 1-2.33-4.033 2.34 2.34 0 0 0 0-3.831A2.34 2.34 0 0 1 6.35 6.051a2.34 2.34 0 0 0 3.319-1.915"
    />
    <circle cx="12" cy="12" r="3" />
  {:else if name === "x"}
    <path d="M18 6 6 18" />
    <path d="m6 6 12 12" />
  {:else if name === "plus"}
    <path d="M5 12h14" />
    <path d="M12 5v14" />
  {:else if name === "chevron-down"}
    <path d="m6 9 6 6 6-6" />
  {/if}
</svg>
