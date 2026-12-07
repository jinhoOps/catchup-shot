<script lang="ts">
  // "◔ 글자 읽는 중 120/340" (DESIGN.md §2, §6-2): 14px 진행 고리 + 숫자.
  import { ko } from "../i18n/ko";

  let { done, total }: { done: number; total: number } = $props();

  /** 고리 길이(%). pathLength=100 기준 */
  const pct = $derived(total > 0 ? Math.min(100, Math.max(0, (done / total) * 100)) : 0);
</script>

<span
  class="flex shrink-0 items-center gap-1.5 text-xs whitespace-nowrap text-text-muted tabular-nums"
  role="progressbar"
  aria-label={ko.ocrProgressLabel}
  aria-valuemin={0}
  aria-valuemax={total}
  aria-valuenow={done}
>
  <svg width="14" height="14" viewBox="0 0 24 24" aria-hidden="true" class="shrink-0">
    <circle cx="12" cy="12" r="9" fill="none" stroke="var(--border)" stroke-width="3" />
    <circle
      cx="12"
      cy="12"
      r="9"
      fill="none"
      stroke="var(--tomato)"
      stroke-width="3"
      stroke-linecap="round"
      pathLength="100"
      stroke-dasharray="{pct} 100"
      transform="rotate(-90 12 12)"
      class="transition-[stroke-dasharray] duration-300 ease-out motion-reduce:transition-none"
    />
  </svg>
  {ko.ocrProgress(done, total)}
</span>
