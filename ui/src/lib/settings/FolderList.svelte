<script lang="ts">
  // 감시 폴더 목록 (DESIGN.md §6-4, §7 상태 점). 녹색은 쓰지 않습니다: 감시 중은 --text-muted 점, 접근 불가는 Tomato 점.
  import IconButton from "../components/IconButton.svelte";
  import Icon from "../components/Icon.svelte";
  import { ko } from "../i18n/ko";
  import type { WatchFolder } from "../types";

  let {
    folders,
    editable,
    busy = false,
    onadd,
    onremove,
  }: {
    folders: WatchFolder[];
    /** 설정을 못 불러왔으면 저장할 수 없으므로 추가·빼기를 숨깁니다. */
    editable: boolean;
    /** 폴더 선택·저장 중 */
    busy?: boolean;
    onadd: () => void;
    onremove: (path: string) => void;
  } = $props();

  let addButton = $state<HTMLButtonElement>();

  /** 줄을 지우면 그 안의 버튼 포커스가 사라지므로 "폴더 추가"로 옮깁니다. */
  export function focusAdd() {
    addButton?.focus();
  }

  const status = (f: WatchFolder) =>
    !f.accessible ? ko.settings.inaccessible : f.isDefault ? ko.settings.watchingDefault : ko.settings.watching;
</script>

<ul class="m-0 list-none p-0" aria-busy={busy} aria-label={ko.settings.foldersList}>
  {#each folders as folder (folder.path)}
    <li class="flex min-h-[56px] items-center gap-[12px] border-b border-divider py-[8px] pr-[10px] pl-[16px] last:border-b-0">
      <span
        class={["size-[8px] shrink-0 rounded-full", folder.accessible ? "bg-text-muted" : "bg-tomato"]}
        aria-hidden="true"
      ></span>
      <div class="min-w-0 flex-1">
        <p class="m-0 truncate text-[14px]" title={folder.path}>{folder.path}</p>
        <p class={["m-0 mt-[2px] text-[12px]", folder.accessible ? "text-text-muted" : "text-tomato-text"]}>
          {status(folder)}
        </p>
      </div>
      {#if editable && folders.length > 1}
        <IconButton
          icon="x"
          iconSize={16}
          label={ko.settings.removeFolder(folder.path)}
          onclick={() => {
            if (!busy) onremove(folder.path);
          }}
        />
      {/if}
    </li>
  {/each}
</ul>
{#if editable}
  <button
    bind:this={addButton}
    type="button"
    aria-busy={busy}
    class={[
      "flex h-[44px] w-full items-center gap-[6px] rounded-b-[9px] border-t border-divider px-[16px] text-left text-[14px] font-medium text-tomato-text",
      "transition-colors duration-100 hover:bg-divider active:bg-border motion-reduce:transition-none",
      "focus-visible:outline-offset-[-2px]",
      busy && "opacity-60",
    ]}
    onclick={() => {
      if (!busy) onadd();
    }}
  >
    <Icon name="plus" size={16} />
    {ko.settings.addFolder}
  </button>
{/if}
