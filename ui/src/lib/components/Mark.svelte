<script lang="ts">
  // DESIGN.md §1-2 "위에서 본 토마토 ◎". 20px 이하에서는 별 꼭지를 점으로 단순화합니다.
  let { size = 24 }: { size?: number } = $props();
  const small = $derived(size <= 20);
</script>

<svg width={size} height={size} viewBox="0 0 24 24" aria-hidden="true" class="shrink-0">
  <circle cx="12" cy="12" r="10.5" fill="var(--tomato)" />
  <circle
    cx="12"
    cy="12"
    r="6.6"
    fill="none"
    stroke="var(--on-tomato)"
    stroke-width={small ? 1.8 : 1.3}
    opacity="0.92"
  />
  {#if small}
    <circle cx="12" cy="12" r="2.2" fill="var(--leaf)" />
  {:else}
    <path
      d="M12 8.4L12.85 10.83 15.42 10.89 13.38 12.45 14.12 14.91 12 13.45 9.88 14.91 10.62 12.45 8.58 10.89 11.15 10.83Z"
      fill="var(--leaf)"
      stroke="var(--leaf)"
      stroke-width="0.6"
      stroke-linejoin="round"
    />
  {/if}
</svg>
