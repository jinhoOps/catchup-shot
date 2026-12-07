<script lang="ts">
  // DESIGN.md §1-2 "접시에 올린 토마토 ◎". 20px 이하에서는 안쪽 테를 빼고 별 꼭지를 점으로 단순화합니다.
  let { size = 24 }: { size?: number } = $props();
  const small = $derived(size <= 20);
</script>

<svg width={size} height={size} viewBox="0 0 24 24" aria-hidden="true" class="shrink-0">
  <circle cx="12" cy="12" r="11" fill="var(--plate)" stroke="var(--plate-line)" stroke-width="0.8" />
  {#if !small}
    <circle cx="12" cy="12" r="8.7" fill="none" stroke="var(--plate-line)" stroke-width="0.7" />
  {/if}
  <circle cx="12" cy="12" r={small ? 7.4 : 6.6} fill="var(--tomato)" />
  {#if small}
    <circle cx="12" cy="12" r="2" fill="var(--leaf)" />
  {:else}
    <path
      d="M12.00 9.30 L12.65 11.11 L14.57 11.17 L13.05 12.34 L13.59 14.18 L12.00 13.10 L10.41 14.18 L10.95 12.34 L9.43 11.17 L11.35 11.11Z"
      fill="var(--leaf)"
      stroke="var(--leaf)"
      stroke-width="0.5"
      stroke-linejoin="round"
    />
  {/if}
</svg>
