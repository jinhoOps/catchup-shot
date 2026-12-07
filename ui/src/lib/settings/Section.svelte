<script lang="ts" module>
  /** 섹션 아래 한 줄 문구. error는 --tomato-text, info는 --text-muted. */
  export interface SectionMessage {
    text: string;
    tone: "error" | "info";
  }
</script>

<script lang="ts">
  // 설정 섹션: 제목(13/700) + 묶음 카드(모서리 10, --surface, 1px 테두리) + 아래 문구 (DESIGN.md §4, §5, §6-4).
  import type { Snippet } from "svelte";

  let {
    id,
    title,
    message = null,
    children,
  }: {
    id: string;
    title: string;
    message?: SectionMessage | null;
    children: Snippet;
  } = $props();
</script>

<section aria-labelledby={id}>
  <h2 {id} class="m-0 mb-[8px] px-[4px] text-[13px] font-bold">{title}</h2>
  <div class="rounded-[10px] border border-border bg-surface">
    {@render children()}
  </div>
  <div aria-live="polite">
    {#if message}
      <p
        class={[
          "m-0 mt-[8px] px-[4px] text-[12px]",
          message.tone === "error" ? "text-tomato-text" : "text-text-muted",
        ]}
      >
        {message.text}
      </p>
    {/if}
  </div>
</section>
