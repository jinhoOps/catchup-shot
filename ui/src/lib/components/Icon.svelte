<script lang="ts" module>
  /** 쓰는 lucide 아이콘만 옮겨 둡니다(의존성 없이 인라인 SVG). */
  export type IconName =
    | "settings"
    | "x"
    | "plus"
    | "chevron-down"
    | "alert-triangle"
    | "mouse-pointer"
    | "pen"
    | "highlighter"
    | "eraser"
    | "arrow-up-right"
    | "square"
    | "square-dashed"
    | "number-stamp"
    | "mosaic"
    | "mosaic-pen"
    | "crop"
    | "cut-middle"
    | "scan-text"
    | "undo"
    | "redo"
    | "save"
    | "copy"
    | "maximize"
    | "minus"
    | "check";
</script>

<script lang="ts">
  // DESIGN.md §5: 16~18px 선 아이콘, stroke 1.75.
  let { name, size = 16, accent }: { name: IconName; size?: number; accent?: string } = $props();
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
  {:else if name === "alert-triangle"}
    <path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3" />
    <path d="M12 9v4" />
    <path d="M12 17h.01" />
  {:else if name === "mouse-pointer"}
    <path
      d="M4.037 4.688a.495.495 0 0 1 .651-.651l16 6.5a.5.5 0 0 1-.063.947l-6.124 1.58a2 2 0 0 0-1.438 1.435l-1.579 6.126a.5.5 0 0 1-.947.063z"
    />
  {:else if name === "pen"}
    {#if accent}
      <path d="M8.83 19.16 21.174 6.812a1 1 0 0 0-3.986-3.987L4.84 15.17" />
      <path
        d="M3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"
        fill={accent}
        stroke="none"
      />
    {:else}
      <path
        d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"
      />
    {/if}
  {:else if name === "highlighter"}
    {#if accent}
      <path d="m9 11-6 6v3h9l3-3z" fill={accent} stroke="none" />
    {/if}
    <path d="m9 11-6 6v3h9l3-3" />
    <path d="m22 12-4.6 4.6a2 2 0 0 1-2.8 0l-5.2-5.2a2 2 0 0 1 0-2.8L14 4" />
  {:else if name === "eraser"}
    <path
      d="M21 21H8a2 2 0 0 1-1.42-.587l-3.994-3.999a2 2 0 0 1 0-2.828l10-10a2 2 0 0 1 2.829 0l5.999 6a2 2 0 0 1 0 2.828L12.834 21"
    />
    <path d="m5.082 11.09 8.828 8.828" />
  {:else if name === "arrow-up-right"}
    <path d="M7 7h10v10" />
    <path d="M7 17 17 7" />
  {:else if name === "square"}
    <rect width="18" height="18" x="3" y="3" rx="2" />
  {:else if name === "number-stamp"}
    <circle cx="12" cy="12" r="9.5" />
    <path d="M9.75 9.25 12.5 7.5v9" />
  {:else if name === "mosaic"}
    <g fill="currentColor" stroke="none">
      <rect x="3" y="3" width="4.5" height="4.5" />
      <rect x="12" y="3" width="4.5" height="4.5" />
      <rect x="7.5" y="7.5" width="4.5" height="4.5" />
      <rect x="16.5" y="7.5" width="4.5" height="4.5" />
      <rect x="3" y="12" width="4.5" height="4.5" />
      <rect x="12" y="12" width="4.5" height="4.5" />
      <rect x="7.5" y="16.5" width="4.5" height="4.5" />
      <rect x="16.5" y="16.5" width="4.5" height="4.5" />
    </g>
  {:else if name === "mosaic-pen"}
    <g transform="rotate(-45 12 12)">
      <rect x="3" y="8.25" width="18" height="7.5" rx="3.75" stroke-width="1.2" />
      <g fill="currentColor" stroke="none">
        <path d="M12.2 9.6h4.9a2.4 2.4 0 0 1 0 4.8h-4.9z" />
        <rect x="10" y="9.75" width="1.5" height="1.5" />
        <rect x="10" y="12.75" width="1.5" height="1.5" />
        <rect x="8.25" y="11.25" width="1.5" height="1.5" />
        <rect x="6.5" y="9.75" width="1.5" height="1.5" />
        <rect x="6.5" y="12.75" width="1.5" height="1.5" />
      </g>
    </g>
  {:else if name === "square-dashed"}
    <path d="M5 3a2 2 0 0 0-2 2" />
    <path d="M19 3a2 2 0 0 1 2 2" />
    <path d="M21 19a2 2 0 0 1-2 2" />
    <path d="M5 21a2 2 0 0 1-2-2" />
    <path d="M9 3h1" />
    <path d="M9 21h1" />
    <path d="M14 3h1" />
    <path d="M14 21h1" />
    <path d="M3 9v1" />
    <path d="M21 9v1" />
    <path d="M3 14v1" />
    <path d="M21 14v1" />
  {:else if name === "crop"}
    <path d="M6 2v14a2 2 0 0 0 2 2h14" />
    <path d="M18 22V8a2 2 0 0 0-2-2H2" />
  {:else if name === "cut-middle"}
    <path d="M4 7V5a2 2 0 0 1 2-2h12a2 2 0 0 1 2 2v2" />
    <path d="M4 17v2a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-2" />
    <path d="M3 12h2" />
    <path d="M19 12h2" />
    <path d="m9.5 7.5 2.5 2.5 2.5-2.5" />
    <path d="m9.5 16.5 2.5-2.5 2.5 2.5" />
  {:else if name === "scan-text"}
    <path d="M3 7V5a2 2 0 0 1 2-2h2" />
    <path d="M17 3h2a2 2 0 0 1 2 2v2" />
    <path d="M21 17v2a2 2 0 0 1-2 2h-2" />
    <path d="M7 21H5a2 2 0 0 1-2-2v-2" />
    <path d="M7 8h8" />
    <path d="M7 12h10" />
    <path d="M7 16h6" />
  {:else if name === "undo"}
    <path d="M9 14 4 9l5-5" />
    <path d="M4 9h10.5a5.5 5.5 0 0 1 5.5 5.5a5.5 5.5 0 0 1-5.5 5.5H11" />
  {:else if name === "redo"}
    <path d="m15 14 5-5-5-5" />
    <path d="M20 9H9.5A5.5 5.5 0 0 0 4 14.5A5.5 5.5 0 0 0 9.5 20H13" />
  {:else if name === "save"}
    <path
      d="M15.2 3a2 2 0 0 1 1.4.6l3.8 3.8a2 2 0 0 1 .6 1.4V19a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z"
    />
    <path d="M17 21v-7a1 1 0 0 0-1-1H8a1 1 0 0 0-1 1v7" />
    <path d="M7 3v4a1 1 0 0 0 1 1h7" />
  {:else if name === "copy"}
    <rect width="14" height="14" x="8" y="8" rx="2" ry="2" />
    <path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2" />
  {:else if name === "maximize"}
    <rect width="14" height="14" x="5" y="5" rx="2" />
  {:else if name === "minus"}
    <path d="M5 12h14" />
  {:else if name === "check"}
    <path d="M20 6 9 17l-5-5" />
  {/if}
</svg>
