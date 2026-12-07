<script lang="ts">
  // 스위치 (DESIGN.md §7): 40×22, 켜짐 Tomato / 꺼짐 --switch-off, 16px 흰 손잡이, 포커스 링 2px Tomato.
  // 제어 컴포넌트입니다. 누르면 onchange(다음 값)만 부르고, 실제 값은 부모가 checked로 내려 줍니다.
  // Space(와 Enter)는 button의 기본 동작으로 click이 됩니다.

  let {
    checked,
    onchange,
    id,
    disabled = false,
    labelledby,
    describedby,
  }: {
    checked: boolean;
    onchange: (next: boolean) => void;
    /** <label for>로 이름을 붙일 때 */
    id?: string;
    disabled?: boolean;
    labelledby?: string;
    describedby?: string;
  } = $props();
</script>

<button
  {id}
  type="button"
  role="switch"
  aria-checked={checked}
  aria-labelledby={labelledby}
  aria-describedby={describedby}
  {disabled}
  class={[
    "switch relative inline-flex h-[22px] w-[40px] shrink-0 items-center rounded-full",
    "transition-colors duration-100 motion-reduce:transition-none",
    "disabled:cursor-default disabled:opacity-50",
    checked ? "bg-tomato" : "bg-(--switch-off)",
  ]}
  onclick={() => onchange(!checked)}
>
  <span
    aria-hidden="true"
    class={[
      "absolute top-[3px] left-[3px] size-[16px] rounded-full bg-on-tomato",
      "transition-transform duration-100 ease-(--ease-out) motion-reduce:transition-none",
      checked && "translate-x-[18px]",
    ]}
  ></span>
</button>

<style>
  .switch:focus-visible {
    outline: 2px solid var(--tomato);
    outline-offset: 2px;
  }
</style>
