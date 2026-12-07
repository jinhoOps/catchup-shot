<script lang="ts">
  // 설정 창 (DESIGN.md §6-4, 560 × 680, 프레임 없음). 이미 동작하는 기능만 둡니다.
  import { onMount } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import {
    getLaunchAtLogin,
    getSettings,
    getWatchFolders,
    pickFolder,
    setLaunchAtLogin,
    setSettings,
  } from "./lib/api";
  import IconButton from "./lib/components/IconButton.svelte";
  import Mark from "./lib/components/Mark.svelte";
  import { ko } from "./lib/i18n/ko";
  import { appVersion } from "./lib/settings/api";
  import FolderList from "./lib/settings/FolderList.svelte";
  import { errorText, withFolder, withoutFolder } from "./lib/settings/folders";
  import Section, { type SectionMessage } from "./lib/settings/Section.svelte";
  import ToggleRow from "./lib/settings/ToggleRow.svelte";
  import type { Settings, WatchFolder } from "./lib/types";

  const t = ko.settings;

  let settings = $state<Settings | null>(null);
  /** 실제로 감시 중인 폴더. 저장된 목록이 비어 있으면 기본 폴더 하나가 옵니다. */
  let folders = $state<WatchFolder[]>([]);
  let launchAtLogin = $state<boolean | null>(null);
  let version = $state<string | null>(null);

  let foldersMessage = $state<SectionMessage | null>(null);
  let behaviorMessage = $state<SectionMessage | null>(null);
  let powerMessage = $state<SectionMessage | null>(null);
  let foldersBusy = $state(false);
  let miniPopupBusy = false;
  let batterySaverBusy = false;
  let launchBusy = false;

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
    if (e.key === "Escape" && !e.isComposing) {
      e.preventDefault();
      close();
    }
  }

  onMount(async () => {
    const [s, f, l, v] = await Promise.allSettled([
      getSettings(),
      getWatchFolders(),
      getLaunchAtLogin(),
      appVersion(),
    ]);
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
  });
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
        <!-- TODO(M6): 갤러리 단축키(kbd), 클립보드 캡처. -->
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
          id="launch-at-login"
          label={t.launchAtLogin}
          caption={t.launchAtLoginCaption}
          checked={launchAtLogin ?? false}
          disabled={launchAtLogin === null}
          onchange={setLaunch}
        />
      </Section>

      <Section id="storage-power" title={t.storagePowerTitle} message={powerMessage}>
        <!-- TODO(M5): WebP 옵트인 스위치를 이 섹션 위쪽에 둡니다. -->
        <ToggleRow
          id="battery-saver"
          label={t.batterySaver}
          caption={t.batterySaverCaption}
          checked={settings?.batterySaver ?? false}
          disabled={settings === null}
          onchange={setBatterySaver}
        />
      </Section>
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
