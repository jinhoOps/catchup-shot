<script lang="ts">
  // Esc(검색어 지우기 → 창 닫기)는 Gallery가 받습니다 (DESIGN.md §8).
  import Gallery from "./lib/components/Gallery.svelte";
</script>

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
