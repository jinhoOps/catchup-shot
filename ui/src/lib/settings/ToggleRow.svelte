<script lang="ts">
  // 설정 한 줄: 왼쪽에 라벨과 설명 캡션, 오른쪽에 스위치 (DESIGN.md §6-4).
  import Switch from "../components/Switch.svelte";

  let {
    id,
    label,
    caption,
    checked,
    disabled = false,
    onchange,
  }: {
    /** 스위치 id. 라벨(for)과 캡션(describedby) id도 여기서 만듭니다. */
    id: string;
    label: string;
    caption: string;
    checked: boolean;
    disabled?: boolean;
    onchange: (next: boolean) => void;
  } = $props();
</script>

<div class="flex items-center gap-[16px] px-[16px] py-[14px]">
  <div class="min-w-0 flex-1">
    <label for={id} class="block text-[14px]">{label}</label>
    <p id="{id}-caption" class="m-0 mt-[2px] text-[12px] text-text-muted">{caption}</p>
  </div>
  <Switch {id} {checked} {disabled} {onchange} describedby="{id}-caption" />
</div>
