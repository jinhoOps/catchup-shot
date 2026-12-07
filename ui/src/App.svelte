<script lang="ts">
  import { hideGallery } from "./lib/api";
  import Gallery from "./lib/components/Gallery.svelte";

  function onKeydown(e: KeyboardEvent) {
    if (e.key === "Escape") hideGallery();
  }
</script>

<svelte:window onkeydown={onKeydown} />

<div class="window-enter h-screen">
  <Gallery />
</div>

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
