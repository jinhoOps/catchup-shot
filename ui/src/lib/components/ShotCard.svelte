<script lang="ts">
  import { thumbUrl } from "../api";
  import { resolution, timeLabel } from "../format";
  import { ko } from "../i18n/ko";
  import type { ShotDto } from "../types";

  let { shot }: { shot: ShotDto } = $props();
  const src = $derived(shot.thumbPath ? thumbUrl(shot.thumbPath) : null);
</script>

<figure class="m-0 min-w-0" title={shot.fileName}>
  <div class="aspect-[16/10] overflow-hidden rounded-lg border border-border bg-surface">
    {#if src}
      <img
        {src}
        alt={shot.fileName}
        loading="lazy"
        decoding="async"
        draggable="false"
        class="size-full object-cover"
      />
    {:else}
      <div class="size-full animate-pulse bg-divider" role="img" aria-label={ko.thumbLoading}></div>
    {/if}
  </div>
  <figcaption class="mt-1.5 flex justify-between gap-2 text-xs text-text-muted tabular-nums">
    <span>{timeLabel(shot.createdAt)}</span>
    <span>{resolution(shot)}</span>
  </figcaption>
</figure>
