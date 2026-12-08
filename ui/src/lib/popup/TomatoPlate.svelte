<script lang="ts">
  // 새 스크린샷 알림용 토마토 접시 애니메이션 (DESIGN.md §5 "차림").
  // 접시 위에 빨간 토마토가 쏙 올라앉고 한 번의 파동 링이 퍼집니다.
  let {
    size = 40,
    dropSeq = 0,
    dragging = false,
  }: {
    size?: number;
    dropSeq?: number;
    dragging?: boolean;
  } = $props();

  const small = $derived(size <= 24);
</script>

<span
  class={[
    "relative inline-flex shrink-0 items-center justify-center transition-transform duration-100 group-hover:-translate-y-px motion-reduce:transition-none",
    dragging && "opacity-60",
  ]}
  style="width: {size}px; height: {size}px;"
  aria-hidden="true"
>
  <svg width={size} height={size} viewBox="0 0 40 40" class="overflow-visible">
    <!-- 접시 -->
    <circle cx="20" cy="21" r="15" fill="var(--plate)" stroke="var(--plate-line)" stroke-width="1.2" />
    {#if !small}
      <circle cx="20" cy="21" r="11.6" fill="none" stroke="var(--plate-line)" stroke-width="0.9" />
    {/if}

    <!-- 새 스크린샷이 들어올 때마다 토마토가 접시에 올라앉고 고리가 한 번 퍼집니다. -->
    {#key dropSeq}
      <circle
        cx="20"
        cy="21"
        r="10"
        fill="none"
        stroke="var(--tomato)"
        stroke-width="1.6"
        class="tomato-ripple"
      />
      <g class="tomato-drop">
        <circle cx="20" cy="21" r={small ? 9.6 : 8.8} fill="var(--tomato)" />
        {#if small}
          <circle cx="20" cy="21" r="2.6" fill="var(--leaf)" />
        {:else}
          <g transform="translate(20 21) scale(1.22) translate(-12 -12)">
            <path
              d="M12.00 9.30 L12.65 11.11 L14.57 11.17 L13.05 12.34 L13.59 14.18 L12.00 13.10 L10.41 14.18 L10.95 12.34 L9.43 11.17 L11.35 11.11Z"
              fill="var(--leaf)"
              stroke="var(--leaf)"
              stroke-width="0.5"
              stroke-linejoin="round"
            />
          </g>
        {/if}
      </g>
    {/key}
  </svg>
</span>

<style>
  .tomato-drop {
    transform-origin: 20px 21px;
    animation: plate-drop 280ms var(--ease-out) both;
  }
  .tomato-ripple {
    transform-origin: 20px 21px;
    animation: plate-ripple 600ms var(--ease-out) both;
  }
  @keyframes plate-drop {
    from {
      opacity: 0;
      transform: translateY(-7px) scale(0.84);
    }
    to {
      opacity: 1;
      transform: translateY(0) scale(1);
    }
  }
  @keyframes plate-ripple {
    from {
      opacity: 0.72;
      transform: scale(0.9);
    }
    to {
      opacity: 0;
      transform: scale(1.78);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .tomato-drop {
      animation: plate-fade 160ms linear both;
    }
    .tomato-ripple {
      display: none;
    }
    @keyframes plate-fade {
      from {
        opacity: 0;
      }
      to {
        opacity: 1;
      }
    }
  }
</style>
