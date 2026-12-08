<script lang="ts">
  // 설정 창 동작 섹션: "갤러리 열기 단축키" (kbd 칩 표시, 클릭하여 새 조합 녹화).
  import { onDestroy } from "svelte";
  import { setHotkeySuspended } from "../api";
  import Icon from "../components/Icon.svelte";
  import { ko } from "../i18n/ko";
  import { eventToHotkey, knownShortcutWarning, splitHotkey } from "./hotkey";

  let {
    id,
    label,
    caption,
    value,
    disabled = false,
    error = null,
    recording = $bindable(false),
    onstartrecord,
    onchange,
  }: {
    id: string;
    label: string;
    caption: string;
    value: string;
    disabled?: boolean;
    error?: string | null;
    recording?: boolean;
    onstartrecord?: () => void;
    onchange: (next: string) => Promise<void> | void;
  } = $props();

  const t = ko.settings;

  let button = $state<HTMLButtonElement>();
  let localError = $state<string | null>(null);
  let busy = $state(false);

  const keys = $derived(splitHotkey(value));
  const shownError = $derived(localError ?? error);
  const conflictWarning = $derived(recording || shownError ? null : knownShortcutWarning(value));

  function startRecording() {
    if (disabled || busy) return;
    if (recording) {
      stopRecording();
      return;
    }
    onstartrecord?.();
    recording = true;
    localError = null;
    button?.focus();
    void setHotkeySuspended(true).catch((err: unknown) => console.error(err));
  }

  function stopRecording() {
    if (!recording) return;
    recording = false;
    localError = null;
    void setHotkeySuspended(false).catch((err: unknown) => console.error(err));
  }

  /** 탭 전환 등으로 단축키 녹화를 밖에서 중단할 때 부릅니다. */
  export function cancelRecording() {
    stopRecording();
  }

  async function applyCombo(next: string) {
    recording = false;
    localError = null;
    busy = true;
    try {
      await onchange(next);
    } finally {
      busy = false;
    }
  }

  function onkeydown(e: KeyboardEvent) {
    if (!recording) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.repeat) return;

    const result = eventToHotkey(e);
    switch (result.kind) {
      case "ignore":
        return;
      case "cancel":
        stopRecording();
        return;
      case "clear":
        void applyCombo("");
        return;
      case "need-modifier":
        localError = t.hotkeyNeedModifier;
        return;
      case "unsupported":
        localError = t.hotkeyUnsupported;
        return;
      case "combo":
        void applyCombo(result.value);
        return;
    }
  }

  function onblur() {
    if (recording) stopRecording();
  }

  onDestroy(() => {
    if (recording) {
      void setHotkeySuspended(false).catch(() => undefined);
    }
  });
</script>

<div>
  <div class="flex items-center gap-[16px] px-[16px] py-[14px]">
    <div class="min-w-0 flex-1">
      <label for={id} class="block text-[14px]">{label}</label>
      <p id="{id}-caption" class="m-0 mt-[2px] text-[12px] text-text-muted">{caption}</p>
      <div class="mt-[10px] flex items-center gap-[8px]">
        <button
          type="button"
          disabled={disabled || busy}
          class="inline-flex h-[28px] items-center rounded-[7px] border border-border bg-bg px-[10px] text-[12px] font-medium transition-colors duration-100 hover:bg-divider active:bg-border disabled:cursor-default disabled:opacity-50 motion-reduce:transition-none"
          onmousedown={(e) => {
            // 녹화 중 마우스 클릭으로 포커스가 먼저 빠져나가 취소되는 일을 막습니다.
            e.preventDefault();
          }}
          onclick={() => (recording ? stopRecording() : startRecording())}
        >
          {recording ? t.hotkeyCancel : t.hotkeyChange}
        </button>
        <button
          type="button"
          disabled={disabled || busy || !value}
          class="inline-flex h-[28px] items-center rounded-[7px] border border-border bg-bg px-[10px] text-[12px] font-medium transition-colors duration-100 hover:bg-divider active:bg-border disabled:cursor-default disabled:opacity-40 motion-reduce:transition-none"
          onmousedown={(e) => e.preventDefault()}
          onclick={() => void applyCombo("")}
        >
          {t.hotkeyClear}
        </button>
      </div>
    </div>
    <div class="flex shrink-0 items-center gap-[8px]">
      {#if conflictWarning}
        <span class="group/warn relative inline-flex items-center">
          <button
            type="button"
            aria-label={conflictWarning}
            aria-describedby="{id}-conflict-tooltip"
            title={conflictWarning}
            class="inline-flex size-[24px] cursor-help items-center justify-center rounded-[6px] text-tomato-text transition-colors duration-100 hover:bg-tomato-soft focus-visible:bg-tomato-soft motion-reduce:transition-none"
          >
            <Icon name="alert-triangle" size={16} />
          </button>
          <span
            id="{id}-conflict-tooltip"
            role="tooltip"
            class="pointer-events-none absolute right-0 bottom-full z-20 mb-[6px] w-max max-w-[260px] rounded-[8px] border border-border bg-toast-bg px-[10px] py-[6px] text-[12px] leading-[16px] text-toast-text opacity-0 shadow-sm transition-opacity duration-100 group-hover/warn:opacity-100 group-focus-within/warn:opacity-100 motion-reduce:transition-none"
          >
            {conflictWarning}
          </span>
        </span>
      {/if}
      <button
        {id}
        bind:this={button}
        type="button"
        aria-describedby="{id}-caption"
        aria-pressed={recording}
        disabled={disabled || busy}
        class={[
          "inline-flex min-h-[38px] shrink-0 items-center gap-[5px] rounded-[9px] border px-[12px] py-[6px]",
          "text-[13px] transition-colors duration-100 motion-reduce:transition-none",
          "disabled:cursor-default disabled:opacity-50",
          recording
            ? "border-tomato bg-tomato-soft font-medium text-tomato-text"
            : "border-border bg-bg hover:bg-divider active:bg-border",
        ]}
        onclick={startRecording}
        {onkeydown}
        {onblur}
      >
        {#if recording}
          <span>{t.hotkeyRecording}</span>
        {:else if keys.length > 0}
          {#each keys as key, idx (idx)}
            <kbd>{key}</kbd>
          {/each}
        {:else}
          <span class="text-text-muted">{t.hotkeyUnset}</span>
        {/if}
      </button>
    </div>
  </div>
  {#if shownError}
    <p class="m-0 px-[16px] pb-[12px] text-[12px] text-tomato-text" role="alert">{shownError}</p>
  {/if}
</div>

<style>
  kbd {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 24px;
    height: 24px;
    padding: 0 8px;
    border: 1px solid var(--border);
    border-radius: 5px;
    background: var(--surface);
    box-shadow: 0 1px 0 var(--border);
    color: var(--text);
    font-family: inherit;
    font-size: 12.5px;
    font-weight: 600;
    line-height: 1;
  }
</style>
