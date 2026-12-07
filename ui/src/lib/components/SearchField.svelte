<script lang="ts">
  // 헤더 검색 입력 (DESIGN.md §6-1, §7): 테두리 없음, 15/400, 입력 중에는 지우기 버튼.
  import { ko } from "../i18n/ko";
  import Icon from "./Icon.svelte";

  let {
    value = $bindable(""),
    input = $bindable(),
    oninput,
    onclear,
    onkeydown,
  }: {
    value?: string;
    /** 갤러리가 포커스를 옮기고 글자를 넘겨줄 때 씁니다. */
    input?: HTMLInputElement;
    oninput: () => void;
    onclear: () => void;
    onkeydown?: (e: KeyboardEvent) => void;
  } = $props();
</script>

<!-- type="search"는 Esc로 값을 스스로 지우므로(갤러리의 Esc 순서와 겹침) text + role을 씁니다. -->
<input
  bind:this={input}
  bind:value
  type="text"
  role="searchbox"
  aria-label={ko.search.label}
  placeholder={ko.search.placeholder}
  autocomplete="off"
  spellcheck="false"
  class="h-9 min-w-0 flex-1 border-0 bg-transparent p-0 text-[15px] font-normal text-text outline-none select-text placeholder:text-placeholder focus-visible:outline-none"
  {oninput}
  {onkeydown}
/>
{#if value}
  <button
    type="button"
    aria-label={ko.search.clear}
    title={ko.search.clear}
    class={[
      "grid size-7 shrink-0 place-items-center rounded-full bg-divider text-text-muted",
      "transition-colors duration-100 hover:bg-border hover:text-text motion-reduce:transition-none",
    ]}
    onclick={onclear}
  >
    <Icon name="x" size={14} />
  </button>
{/if}
