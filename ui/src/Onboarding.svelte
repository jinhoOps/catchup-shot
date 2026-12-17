<script lang="ts">
  // 첫 실행 온보딩 창 (480 × 560, 프레임 없음). 어느 단계에서 닫아도 onboardingDone이 저장됩니다.
  import { onMount } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { getSettings, getWatchFolders, openUrl, pickFolder, setSettings } from "./lib/api";
  import IconButton from "./lib/components/IconButton.svelte";
  import Mark from "./lib/components/Mark.svelte";
  import { ko } from "./lib/i18n/ko";
  import { errorText } from "./lib/settings/folders";
  import { splitHotkey } from "./lib/settings/hotkey";
  import SystemChecks from "./lib/settings/SystemChecks.svelte";
  import ToggleRow from "./lib/settings/ToggleRow.svelte";
  import type { Settings, WatchFolder } from "./lib/types";

  const TOTAL_STEPS = 5;
  const REPO_URL = "https://github.com/jinhoOps/catchup-shot";
  const t = ko.onboarding;

  let step = $state(0);
  let settings = $state<Settings | null>(null);
  let folders = $state<WatchFolder[]>([]);
  let busy = $state(false);
  let trayIconBusy = $state(false);
  let error = $state<string | null>(null);

  const hotkeyParts = $derived(splitHotkey(settings?.galleryHotkey ?? "Alt+Shift+A"));

  let saving: Promise<unknown> = Promise.resolve();
  function save(patch: Partial<Settings>): Promise<Settings> {
    const run = saving.then(async () => {
      if (!settings) throw ko.settings.loadFailed;
      const saved = await setSettings({ ...$state.snapshot(settings), ...patch });
      settings = saved;
      return saved;
    });
    saving = run.catch(() => undefined);
    return run;
  }

  async function changeFolder() {
    if (busy || !settings) return;
    error = null;
    busy = true;
    try {
      const picked = await pickFolder();
      if (!picked) return;
      await save({ watchFolders: [picked] });
      folders = await getWatchFolders();
    } catch (err) {
      error = errorText(err, ko.settings.saveFailed);
    } finally {
      busy = false;
    }
  }

  async function setWebpOptIn(on: boolean) {
    if (!settings || busy) return;
    error = null;
    settings.webpOptIn = on;
    try {
      await save({ webpOptIn: on });
    } catch (err) {
      if (settings) settings.webpOptIn = !on;
      error = errorText(err, ko.settings.saveFailed);
    }
  }

  async function setTrayIconVisible(on: boolean) {
    if (!settings || busy || trayIconBusy) return;
    trayIconBusy = true;
    error = null;
    const previous = settings.showTrayIcon;
    settings.showTrayIcon = on;
    try {
      await save({ showTrayIcon: on });
    } catch (err) {
      if (settings) settings.showTrayIcon = previous;
      error = errorText(err, ko.settings.saveFailed);
    } finally {
      trayIconBusy = false;
    }
  }

  async function finish() {
    if (busy) return;
    busy = true;
    error = null;
    try {
      if (settings && !settings.onboardingDone) {
        await save({ onboardingDone: true });
      }
    } catch (err) {
      console.error(err);
    } finally {
      close();
    }
  }

  async function starRepo() {
    error = null;
    try {
      await openUrl(REPO_URL);
    } catch (err) {
      error = errorText(err, ko.commandFailed);
    }
  }

  function close() {
    getCurrentWindow()
      .close()
      .catch((err: unknown) => console.error(err));
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key === "Escape" && !e.isComposing) {
      e.preventDefault();
      close();
    }
  }

  onMount(() => {
    void (async () => {
      const [s, f] = await Promise.allSettled([getSettings(), getWatchFolders()]);
      if (s.status === "fulfilled") settings = s.value;
      else error = errorText(s.reason, ko.settings.loadFailed);
      if (f.status === "fulfilled") folders = f.value;
    })();
  });
</script>

<svelte:window {onkeydown} />

<div class="window-enter flex h-screen flex-col overflow-hidden rounded-[8px] border border-border bg-bg">
  <header
    class="flex h-[56px] shrink-0 items-center gap-[6px] border-b border-divider pr-[14px] pl-[20px]"
    data-tauri-drag-region
  >
    <span class="flex *:pointer-events-none" data-tauri-drag-region><Mark size={24} /></span>
    <span
      class="font-wordmark text-[21px] leading-none font-semibold tracking-[-0.02em]"
      data-tauri-drag-region
    >
      catchup
    </span>
    <span class="flex-1 self-stretch" data-tauri-drag-region></span>
    <IconButton icon="x" label={t.close} onclick={close} />
  </header>

  <main class="flex min-h-0 flex-1 flex-col px-[24px] py-[24px]">
    {#if step === 0}
      <div class="flex flex-1 flex-col">
        <h1 class="m-0 text-[20px] leading-[1.35] font-bold">{t.welcomeTitle}</h1>
        <p class="m-0 mt-[8px] text-[14px] leading-[1.55] text-text-muted">{t.welcomeBody}</p>

        <div class="mt-[24px] rounded-[6px] border border-border bg-surface p-[16px]">
          <p class="m-0 text-[12px] font-medium text-text-muted">{t.watchFolderLabel}</p>
          <ul class="m-0 mt-[10px] flex list-none flex-col gap-[8px] p-0">
            {#each folders as folder (folder.path)}
              <li class="flex items-center gap-[10px]">
                <span
                  class={["size-[8px] shrink-0 rounded-full", folder.accessible ? "bg-text-muted" : "bg-tomato"]}
                  aria-hidden="true"
                ></span>
                <span class="min-w-0 flex-1 truncate text-[13px]" title={folder.path}>{folder.path}</span>
              </li>
            {/each}
          </ul>
          <div class="mt-[14px] flex justify-end">
            <button
              type="button"
              disabled={busy || settings === null}
              class="h-[32px] rounded-[6px] border border-border px-[12px] text-[13px] font-medium transition-colors duration-100 hover:bg-divider active:bg-border disabled:opacity-50 motion-reduce:transition-none"
              onclick={changeFolder}
            >
              {t.changeFolder}
            </button>
          </div>
        </div>
      </div>
    {:else if step === 1}
      <div class="flex flex-1 flex-col">
        <h1 class="m-0 text-[20px] leading-[1.35] font-bold">{t.systemTitle}</h1>
        <p class="m-0 mt-[8px] text-[14px] leading-[1.55] text-text-muted">{t.systemBody}</p>

        <div class="mt-[18px] min-h-0 overflow-y-auto rounded-[6px] border border-border bg-surface">
          <SystemChecks />
        </div>
      </div>
    {:else if step === 2}
      <div class="flex flex-1 flex-col">
        <h1 class="m-0 text-[20px] leading-[1.35] font-bold">{t.featuresTitle}</h1>
        <p class="m-0 mt-[8px] text-[14px] leading-[1.55] text-text-muted">{t.featuresBody}</p>

        <div class="mt-[22px] rounded-[6px] border border-border bg-surface">
          <ToggleRow
            id="ob-show-tray-icon"
            label={ko.settings.showTrayIcon}
            caption={ko.settings.showTrayIconCaption}
            checked={settings?.showTrayIcon ?? false}
            disabled={settings === null || busy || trayIconBusy}
            onchange={setTrayIconVisible}
          />
          <div class="mx-[16px] border-t border-divider"></div>
          <ToggleRow
            id="ob-webp"
            label={t.webpTitle}
            caption={t.webpCaption}
            checked={settings?.webpOptIn ?? false}
            disabled={settings === null || busy}
            onchange={setWebpOptIn}
          />
        </div>
      </div>
    {:else if step === 3}
      <div class="flex flex-1 flex-col">
        <h1 class="m-0 text-[20px] leading-[1.35] font-bold">{t.usageTitle}</h1>

        <ul class="m-0 mt-[22px] flex list-none flex-col rounded-[6px] border border-border bg-surface p-0">
          <li class="flex items-center justify-between gap-[12px] border-b border-divider px-[16px] py-[16px]">
            <span class="text-[14px] font-medium">{t.usageHotkey}</span>
            <span class="inline-flex shrink-0 items-center gap-[4px]">
              {#if hotkeyParts.length > 0}
                {#each hotkeyParts as key, idx (idx)}
                  <kbd>{key}</kbd>
                {/each}
              {:else}
                <span class="text-[12px] text-text-muted">{ko.settings.hotkeyUnset}</span>
              {/if}
            </span>
          </li>
          <li class="border-b border-divider px-[16px] py-[16px]">
            <p class="m-0 text-[14px] font-medium">{t.usageTray}</p>
            <p class="m-0 mt-[3px] text-[12px] text-text-muted">{t.usageTraySub}</p>
          </li>
          <li class="px-[16px] py-[16px]">
            <p class="m-0 text-[14px] font-medium">{t.usageDrag}</p>
            <p class="m-0 mt-[3px] text-[12px] text-text-muted">{t.usageDragSub}</p>
          </li>
        </ul>
      </div>
    {:else}
      <div class="flex flex-1 flex-col items-center justify-center text-center">
        <Mark size={48} />
        <h1 class="m-0 mt-[16px] text-[22px] leading-[1.3] font-bold">{t.doneTitle}</h1>
        <p class="m-0 mt-[8px] text-[14px] leading-[1.55] text-text-muted">{t.doneBody}</p>

        <div class="mt-[28px] flex w-full max-w-[260px] flex-col gap-[10px]">
          <button
            type="button"
            disabled={busy}
            class="h-[38px] rounded-[6px] bg-tomato px-[16px] text-[14px] font-bold text-on-tomato transition-opacity duration-100 hover:opacity-90 active:opacity-80 disabled:opacity-50"
            onclick={finish}
          >
            {t.start}
          </button>
          <button
            type="button"
            class="inline-flex h-[36px] items-center justify-center rounded-[6px] border border-border bg-surface px-[14px] text-[13px] font-medium transition-colors duration-100 hover:bg-divider active:bg-border motion-reduce:transition-none"
            onclick={starRepo}
          >
            {t.githubStar}
          </button>
        </div>
      </div>
    {/if}

    {#if error}
      <p class="m-0 mt-[12px] text-[12px] text-tomato-text" role="alert">{error}</p>
    {/if}
  </main>

  <footer class="flex h-[58px] shrink-0 items-center justify-between border-t border-divider px-[20px]">
    <div class="flex items-center gap-[6px]" aria-label={t.stepProgress(step + 1, TOTAL_STEPS)}>
      {#each [0, 1, 2, 3, 4] as idx (idx)}
        <span
          class={[
            "size-[7px] rounded-full transition-colors duration-100",
            idx === step ? "bg-tomato" : "bg-(--switch-off)",
          ]}
        ></span>
      {/each}
    </div>

    <div class="flex items-center gap-[8px]">
      {#if step > 0}
        <button
          type="button"
          class="h-[32px] rounded-[6px] border border-border px-[14px] text-[13px] font-medium transition-colors duration-100 hover:bg-divider active:bg-border motion-reduce:transition-none"
          onclick={() => (step -= 1)}
        >
          {t.prev}
        </button>
      {/if}
      {#if step < TOTAL_STEPS - 1}
        <button
          type="button"
          class="h-[32px] rounded-[6px] bg-tomato px-[16px] text-[13px] font-bold text-on-tomato transition-opacity duration-100 hover:opacity-90 active:opacity-80"
          onclick={() => (step += 1)}
        >
          {t.next}
        </button>
      {/if}
    </div>
  </footer>
</div>

<style>
  kbd {
    display: inline-flex;
    align-items: center;
    height: 22px;
    padding: 0 7px;
    border: 1px solid var(--border);
    border-radius: 4px;
    background: var(--bg);
    color: var(--text);
    font-family: inherit;
    font-size: 11px;
    line-height: 1;
  }

  /* 창 열기: fade + 8px 위로 160ms (DESIGN.md §5). 모션 줄이기면 opacity만. */
  .window-enter {
    animation: enter 160ms var(--ease-out);
  }
  @keyframes enter {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .window-enter {
      animation-name: fade;
    }
    @keyframes fade {
      from {
        opacity: 0;
      }
    }
  }
</style>
