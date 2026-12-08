<script lang="ts">
  // 연결된 폴더 목록: 마지막 폴더 이름 + 기본 배지 + 전체 경로 + 카드 바닥에 추가 버튼과 개수.
  // 상태 점은 DESIGN.md §7을 따릅니다(연결 중은 --text-muted, 접근 불가는 Tomato).
  import IconButton from "../components/IconButton.svelte";
  import Icon from "../components/Icon.svelte";
  import { ko } from "../i18n/ko";
  import type { WatchFolder } from "../types";
  import { folderDisplayName } from "./folders";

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

  const t = ko.settings;

  let addButton = $state<HTMLButtonElement>();

  /** 줄을 지우면 그 안의 버튼 포커스가 사라지므로 "폴더 추가"로 옮깁니다. */
  export function focusAdd() {
    addButton?.focus();
  }
</script>

<ul class="m-0 list-none p-0" aria-busy={busy} aria-label={t.foldersList}>
  {#each folders as folder (folder.path)}
    <li class="flex min-h-[58px] items-center gap-[12px] border-b border-divider py-[10px] pr-[10px] pl-[16px] last:border-b-0">
      <span
        class={["size-[8px] shrink-0 rounded-full", folder.accessible ? "bg-text-muted" : "bg-tomato"]}
        aria-hidden="true"
      ></span>
      <div class="min-w-0 flex-1">
        <div class="flex items-center gap-[6px]">
          <span class="truncate text-[14px] font-medium">{folderDisplayName(folder.path)}</span>
          {#if folder.isDefault}
            <span class="shrink-0 rounded-[4px] bg-tomato-soft px-[6px] py-[1px] text-[11px] font-medium text-tomato-text">
              {t.foldersDefaultBadge}
            </span>
          {/if}
        </div>
        <p class="m-0 mt-[2px] truncate text-[12px] text-text-muted" title={folder.path}>{folder.path}</p>
        {#if !folder.accessible}
          <p class="m-0 mt-[2px] text-[12px] text-tomato-text">{t.inaccessible}</p>
        {/if}
      </div>
      {#if editable && folders.length > 1}
        <IconButton
          icon="x"
          iconSize={16}
          label={t.removeFolder(folder.path)}
          onclick={() => {
            if (!busy) onremove(folder.path);
          }}
        />
      {/if}
    </li>
  {/each}
</ul>
{#if editable || folders.length > 0}
  <div class="flex h-[48px] items-center justify-between gap-[12px] border-t border-divider px-[12px]">
    {#if editable}
      <button
        bind:this={addButton}
        type="button"
        aria-busy={busy}
        class={[
          "inline-flex h-[30px] items-center gap-[5px] rounded-[8px] border border-border bg-bg px-[10px] text-[13px] font-medium text-tomato-text",
          "transition-colors duration-100 hover:bg-tomato-soft active:bg-border motion-reduce:transition-none",
          "disabled:cursor-default disabled:opacity-50",
          busy && "opacity-60",
        ]}
        onclick={() => {
          if (!busy) onadd();
        }}
      >
        <Icon name="plus" size={14} />
        {t.addFolder}
      </button>
    {:else}
      <span></span>
    {/if}
    <span class="px-[4px] text-[12px] text-text-muted tabular-nums">{t.foldersCount(folders.length)}</span>
  </div>
{/if}
