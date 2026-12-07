<script lang="ts">
  // 아이콘만 있는 버튼: 32px 누름 영역, 모서리 8px, --text-muted (갤러리 설정, 설정 창 닫기).
  import Icon, { type IconName } from "./Icon.svelte";

  let {
    icon,
    label,
    onclick,
    iconSize = 18,
    disabled = false,
  }: {
    icon: IconName;
    /** aria-label과 툴팁 */
    label: string;
    onclick: () => void;
    iconSize?: number;
    disabled?: boolean;
  } = $props();
</script>

<button
  type="button"
  aria-label={label}
  title={label}
  {disabled}
  class={[
    "grid size-[32px] shrink-0 place-items-center rounded-[8px] text-text-muted",
    "transition-colors duration-100 hover:bg-divider hover:text-text active:bg-border",
    "motion-reduce:transition-none disabled:pointer-events-none disabled:opacity-50",
  ]}
  {onclick}
>
  <Icon name={icon} size={iconSize} />
</button>
