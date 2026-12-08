<script lang="ts">
  // 설정 창 (DESIGN.md §6-4, 560 × 680, 프레임 없음). 이미 동작하는 기능만 둡니다.
  import { onMount, tick } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import {
    getHotkeyError,
    getLaunchAtLogin,
    getSettings,
    getWatchFolders,
    getWebpStats,
    pickFolder,
    setLaunchAtLogin,
    setHotkeySuspended,
    setSettings,
  } from "./lib/api";
  import { bytesLabel } from "./lib/format";
  import IconButton from "./lib/components/IconButton.svelte";
  import Mark from "./lib/components/Mark.svelte";
  import { ko } from "./lib/i18n/ko";
  import { appVersion } from "./lib/settings/api";
  import AdvancedSection from "./lib/settings/AdvancedSection.svelte";
  import FolderList from "./lib/settings/FolderList.svelte";
  import { errorText, withFolder, withoutFolder } from "./lib/settings/folders";
  import HotkeyRow from "./lib/settings/HotkeyRow.svelte";
  import Section, { type SectionMessage } from "./lib/settings/Section.svelte";
  import ToggleRow from "./lib/settings/ToggleRow.svelte";
  import UpdateSection from "./lib/settings/UpdateSection.svelte";
  import { EVENTS, type Settings, type WatchFolder, type WebpStats } from "./lib/types";

  const t = ko.settings;

  let settings = $state<Settings | null>(null);
  /** 실제로 감시 중인 폴더. 저장된 목록이 비어 있으면 기본 폴더 하나가 옵니다. */
  let folders = $state<WatchFolder[]>([]);
  let launchAtLogin = $state<boolean | null>(null);
  let version = $state<string | null>(null);

  let foldersMessage = $state<SectionMessage | null>(null);
  let behaviorMessage = $state<SectionMessage | null>(null);
  let hotkeyError = $state<string | null>(null);
  let hotkeyRecording = $state(false);
  let powerMessage = $state<SectionMessage | null>(null);
  let foldersBusy = $state(false);
  let miniPopupBusy = false;
  let clipboardBusy = false;
  let batterySaverBusy = false;
  let launchBusy = false;
  let webpBusy = false;

  /** WebP 통계. 못 불러왔으면 null. */
  let webpStats = $state<WebpStats | null>(null);
  /** 켜기 전 확인 중인지(창 안에서 묻습니다). */
  let webpConfirming = $state(false);
  let webpCancelButton = $state<HTMLButtonElement>();

  const webpStatsText = $derived.by(() => {
    if (!webpStats || !settings) return "";
    const pending = settings.webpOptIn && webpStats.pending > 0 ? webpStats.pending : null;
    return t.webpStats(webpStats.converted, bytesLabel(webpStats.savedBytes), pending);
  });

  let folderList = $state<ReturnType<typeof FolderList>>();

  const error = (err: unknown, fallback: string): SectionMessage => ({
    text: errorText(err, fallback),
    tone: "error",
  });

  // 저장은 한 번에 하나씩 보내고, 각 저장은 바로 앞 저장 결과 위에 바뀐 값만 얹습니다.
  let saving: Promise<unknown> = Promise.resolve();
  function save(patch: Partial<Settings>): Promise<Settings> {
    const run = saving.then(async () => {
      if (!settings) throw t.loadFailed;
      const saved = await setSettings({ ...$state.snapshot(settings), ...patch });
      settings = saved;
      return saved;
    });
    saving = run.catch(() => undefined);
    return run;
  }

  /** 폴더 목록을 저장하고, 상태 점을 위해 실제 감시 목록을 다시 받습니다. */
  async function saveFolders(next: string[]) {
    await save({ watchFolders: next });
    folders = await getWatchFolders();
  }

  async function addFolder() {
    foldersMessage = null;
    foldersBusy = true;
    try {
      const path = await pickFolder();
      if (!path) return;
      // 저장된 목록이 비어 있으면 화면에 보이는 실제 목록(기본 폴더)을 그대로 이어서 씁니다.
      const next = withFolder(
        folders.map((f) => f.path),
        path,
      );
      if (!next) {
        foldersMessage = { text: t.alreadyWatching, tone: "info" };
        return;
      }
      await saveFolders(next);
    } catch (err) {
      foldersMessage = error(err, t.saveFailed);
    } finally {
      foldersBusy = false;
    }
  }

  async function removeFolder(path: string) {
    if (folders.length <= 1) return;
    foldersMessage = null;
    foldersBusy = true;
    try {
      await saveFolders(
        withoutFolder(
          folders.map((f) => f.path),
          path,
        ),
      );
      folderList?.focusAdd();
    } catch (err) {
      foldersMessage = error(err, t.saveFailed);
    } finally {
      foldersBusy = false;
    }
  }

  // 스위치는 바로 바뀌어 보이고, 저장이 실패하면 되돌린 뒤 이유를 아래에 적습니다.
  async function setHotkey(next: string) {
    if (!settings) return;
    hotkeyError = null;
    behaviorMessage = null;
    try {
      await save({ galleryHotkey: next });
    } catch (err) {
      hotkeyError = errorText(err, t.saveFailed);
      void setHotkeySuspended(false).catch(() => undefined);
    }
  }

  async function setMiniPopup(on: boolean) {
    if (!settings || miniPopupBusy) return;
    miniPopupBusy = true;
    behaviorMessage = null;
    settings.miniPopup = on;
    try {
      await save({ miniPopup: on });
    } catch (err) {
      if (settings) settings.miniPopup = !on;
      behaviorMessage = error(err, t.saveFailed);
    } finally {
      miniPopupBusy = false;
    }
  }

  async function setClipboardCapture(on: boolean) {
    if (!settings || clipboardBusy) return;
    clipboardBusy = true;
    behaviorMessage = null;
    settings.clipboardCapture = on;
    try {
      await save({ clipboardCapture: on });
    } catch (err) {
      if (settings) settings.clipboardCapture = !on;
      behaviorMessage = error(err, t.saveFailed);
    } finally {
      clipboardBusy = false;
    }
  }

  async function setBatterySaver(on: boolean) {
    if (!settings || batterySaverBusy) return;
    batterySaverBusy = true;
    powerMessage = null;
    settings.batterySaver = on;
    try {
      await save({ batterySaver: on });
    } catch (err) {
      if (settings) settings.batterySaver = !on;
      powerMessage = error(err, t.saveFailed);
    } finally {
      batterySaverBusy = false;
    }
  }

  /** 업데이트 섹션의 자동 확인 스위치. 실패하면 되돌리고 에러를 섹션에 넘깁니다. */
  async function setAutoUpdateCheck(on: boolean) {
    if (!settings) return;
    settings.autoUpdateCheck = on;
    try {
      await save({ autoUpdateCheck: on });
    } catch (err) {
      if (settings) settings.autoUpdateCheck = !on;
      throw err;
    }
  }

  async function refreshWebpStats() {
    try {
      webpStats = await getWebpStats();
    } catch (err) {
      console.error(err);
    }
  }

  // 켜기는 원본을 휴지통으로 보내는 일이라 창 안에서 한 번 확인합니다. 끄기는 바로 저장합니다.
  async function setWebp(on: boolean) {
    if (!settings || webpBusy) return;
    powerMessage = null;
    if (on) {
      await refreshWebpStats();
      webpConfirming = true;
      await tick();
      webpCancelButton?.focus();
      return;
    }
    webpConfirming = false;
    await saveWebp(false);
  }

  async function saveWebp(on: boolean) {
    if (!settings || webpBusy) return;
    webpBusy = true;
    settings.webpOptIn = on;
    try {
      await save({ webpOptIn: on });
    } catch (err) {
      if (settings) settings.webpOptIn = !on;
      powerMessage = error(err, t.saveFailed);
    } finally {
      webpBusy = false;
    }
    void refreshWebpStats();
  }

  function confirmWebp() {
    webpConfirming = false;
    void saveWebp(true);
  }

  function cancelWebp() {
    webpConfirming = false;
    document.getElementById("webp")?.focus();
  }

  async function setLaunch(on: boolean) {
    if (launchAtLogin === null || launchBusy) return;
    launchBusy = true;
    behaviorMessage = null;
    launchAtLogin = on;
    try {
      await setLaunchAtLogin(on);
    } catch (err) {
      launchAtLogin = !on;
      behaviorMessage = error(err, t.saveFailed);
    } finally {
      launchBusy = false;
    }
  }

  function close() {
    getCurrentWindow()
      .close()
      .catch((err: unknown) => console.error(err));
  }

  function onKeydown(e: KeyboardEvent) {
    if (hotkeyRecording) return;
    if (e.key === "Escape" && !e.isComposing) {
      e.preventDefault();
      // 확인 중이면 확인만 닫습니다.
      if (webpConfirming) cancelWebp();
      else close();
    }
  }

  onMount(() => {
    // 변환이 끝날 때마다 shot:updated가 옵니다. 몰려 와도 통계는 잠깐 모아서 한 번만 다시 읽습니다.
    let timer: ReturnType<typeof setTimeout> | undefined;
    const unlisten = listen(EVENTS.shotUpdated, () => {
      clearTimeout(timer);
      timer = setTimeout(() => void refreshWebpStats(), 300);
    });
    void load();
    return () => {
      clearTimeout(timer);
      void unlisten.then((off) => off()).catch(() => undefined);
    };
  });

  async function load() {
    const [s, f, l, v, w, h] = await Promise.allSettled([
      getSettings(),
      getWatchFolders(),
      getLaunchAtLogin(),
      appVersion(),
      getWebpStats(),
      getHotkeyError(),
    ]);
    if (w.status === "fulfilled") webpStats = w.value;
    else console.error(w.reason);
    if (h.status === "fulfilled") hotkeyError = h.value;
    if (s.status === "fulfilled") settings = s.value;
    if (f.status === "fulfilled") folders = f.value;
    if (l.status === "fulfilled") launchAtLogin = l.value;
    if (v.status === "fulfilled") version = v.value;

    if (s.status === "rejected") {
      // 설정이 없으면 어느 쪽도 저장할 수 없습니다.
      foldersMessage = error(s.reason, t.loadFailed);
      behaviorMessage = error(s.reason, t.loadFailed);
      powerMessage = error(s.reason, t.loadFailed);
    } else if (f.status === "rejected") {
      foldersMessage = error(f.reason, t.loadFailed);
    }
    if (s.status === "fulfilled" && l.status === "rejected") behaviorMessage = error(l.reason, t.loadFailed);
    if (v.status === "rejected") console.error(v.reason);
  }
</script>

<svelte:window onkeydown={onKeydown} />

<div class="window-enter flex h-screen flex-col overflow-hidden rounded-[10px] border border-border bg-bg">
  <header
    class="flex h-[60px] shrink-0 items-center gap-[6px] border-b border-divider pr-[14px] pl-[20px]"
    data-tauri-drag-region
  >
    <!-- 드래그 영역은 그 요소 자신에만 적용되므로 마크 SVG의 클릭은 감싸는 span이 받게 합니다. -->
    <span class="flex *:pointer-events-none" data-tauri-drag-region><Mark size={26} /></span>
    <span
      class="font-wordmark text-[22px] leading-none font-semibold tracking-[-0.02em]"
      data-tauri-drag-region
    >
      catchup
    </span>
    <h1 class="m-0 ml-[6px] text-[14px] font-normal text-text-muted" data-tauri-drag-region>{t.title}</h1>
    <span class="flex-1 self-stretch" data-tauri-drag-region></span>
    <IconButton icon="x" label={t.close} onclick={close} />
  </header>

  <main class="min-h-0 flex-1 overflow-y-auto p-[20px]">
    <div class="flex flex-col gap-[24px]">
      <Section id="folders" title={t.foldersTitle} message={foldersMessage}>
        <FolderList
          bind:this={folderList}
          {folders}
          editable={settings !== null}
          busy={foldersBusy}
          onadd={addFolder}
          onremove={removeFolder}
        />
      </Section>

      <Section id="behavior" title={t.behaviorTitle} message={behaviorMessage}>
        <HotkeyRow
          value={settings?.galleryHotkey ?? ""}
          disabled={settings === null}
          error={hotkeyError}
          bind:recording={hotkeyRecording}
          onchange={setHotkey}
        />
        <div class="mx-[16px] border-t border-divider"></div>
        <ToggleRow
          id="mini-popup"
          label={t.miniPopup}
          caption={t.miniPopupCaption}
          checked={settings?.miniPopup ?? false}
          disabled={settings === null}
          onchange={setMiniPopup}
        />
        <div class="mx-[16px] border-t border-divider"></div>
        <ToggleRow
          id="clipboard-capture"
          label={t.clipboardCapture}
          caption={t.clipboardCaptureCaption}
          checked={settings?.clipboardCapture ?? false}
          disabled={settings === null}
          onchange={setClipboardCapture}
        />
        <div class="mx-[16px] border-t border-divider"></div>
        <ToggleRow
          id="launch-at-login"
          label={t.launchAtLogin}
          caption={t.launchAtLoginCaption}
          checked={launchAtLogin ?? false}
          disabled={launchAtLogin === null}
          onchange={setLaunch}
        />
      </Section>

      <Section id="storage-power" title={t.storagePowerTitle} message={powerMessage}>
        <ToggleRow
          id="webp"
          label={t.webp}
          caption={t.webpCaption}
          checked={(settings?.webpOptIn ?? false) || webpConfirming}
          disabled={settings === null}
          onchange={setWebp}
        />
        {#if webpConfirming}
          <div class="flex flex-col gap-[10px] px-[16px] pb-[14px]" role="group" aria-labelledby="webp-confirm-text">
            <p id="webp-confirm-text" class="m-0 text-[13px]" aria-live="polite">
              {t.webpConfirm(webpStats?.pending ?? 0)}
            </p>
            <div class="flex justify-end gap-[8px]">
              <button
                bind:this={webpCancelButton}
                type="button"
                class="h-[30px] rounded-lg border border-border px-3 text-[13px] font-medium transition-colors duration-100 hover:bg-divider active:bg-border motion-reduce:transition-none"
                onclick={cancelWebp}
              >
                {t.webpCancel}
              </button>
              <button
                type="button"
                class="h-[30px] rounded-lg bg-tomato px-3 text-[13px] font-bold whitespace-nowrap text-on-tomato transition-opacity duration-100 hover:opacity-90 active:opacity-80"
                onclick={confirmWebp}
              >
                {t.webpConfirmButton}
              </button>
            </div>
          </div>
        {:else if webpStatsText}
          <p class="m-0 -mt-[6px] px-[16px] pb-[14px] text-[12px] text-text-muted tabular-nums" aria-live="polite">
            {webpStatsText}
          </p>
        {/if}
        <div class="mx-[16px] border-t border-divider"></div>
        <ToggleRow
          id="battery-saver"
          label={t.batterySaver}
          caption={t.batterySaverCaption}
          checked={settings?.batterySaver ?? false}
          disabled={settings === null}
          onchange={setBatterySaver}
        />
      </Section>

      <UpdateSection
        {version}
        autoCheck={settings?.autoUpdateCheck ?? false}
        disabled={settings === null}
        onautocheck={setAutoUpdateCheck}
      />

      <AdvancedSection />
    </div>
  </main>

  <footer class="shrink-0 py-[14px] text-center text-[12px] text-text-muted tabular-nums">{t.footer(version)}</footer>
</div>

<style>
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
