<script lang="ts">
  // 설정 창 동작 섹션: "갤러리 열기 단축키" (kbd 칩 표시, 클릭하여 새 조합 녹화).
  import { onDestroy } from "svelte";
  import { setHotkeySuspended } from "../api";
  import { ko } from "../i18n/ko";
  import { eventToHotkey, splitHotkey } from "./hotkey";

  let {
    value,
    disabled = false,
    error = null,
    recording = $bindable(false),
    onchange,
  }: {
    value: string;
    disabled?: boolean;
    error?: string | null;
    recording?: boolean;
    onchange: (next: string) => Promise<void> | void;
  } = $props();

  const t = ko.settings;

  let button = $state<HTMLButtonElement>();
  let localError = $state<string | null>(null);
  let busy = $state(false);

  const keys = $derived(splitHotkey(value));
  const shownError = $derived(localError ?? error);

  function startRecording() {
    if (disabled || busy) return;
    if (recording) {
      stopRecording();
      return;
    }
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
      <label for="gallery-hotkey" class="block text-[14px]">{t.hotkey}</label>
      <p id="gallery-hotkey-caption" class="m-0 mt-[2px] text-[12px] text-text-muted">{t.hotkeyCaption}</p>
    </div>
    <button
      id="gallery-hotkey"
      bind:this={button}
      type="button"
      aria-describedby="gallery-hotkey-caption"
      aria-pressed={recording}
      disabled={disabled || busy}
      class={[
        "inline-flex min-h-[30px] shrink-0 items-center gap-[4px] rounded-[8px] border px-[10px] py-[4px]",
        "text-[12px] transition-colors duration-100 motion-reduce:transition-none",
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
  {#if shownError}
    <p class="m-0 px-[16px] pb-[12px] text-[12px] text-tomato-text" role="alert">{shownError}</p>
  {/if}
</div>

<style>
  kbd {
    display: inline-flex;
    align-items: center;
    height: 20px;
    padding: 0 6px;
    border: 1px solid var(--border);
    border-radius: 4px;
    background: var(--surface);
    color: var(--text);
    font-family: inherit;
    font-size: 11px;
    line-height: 1;
  }
</style>
