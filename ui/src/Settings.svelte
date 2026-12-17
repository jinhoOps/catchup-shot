<script lang="ts">
  // 설정 창 (DESIGN.md §6-4, 560 × 840, 프레임 없음): 상단 4개 탭(일반 · 폴더 · 이미지 · 검색).
  import { onMount, tick } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import {
    getHotkeyErrors,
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
  import {
    appVersion,
    convertExistingWebp,
    getOcrStats,
    getOrganizeStats,
    organizeExistingShots,
  } from "./lib/settings/api";
  import {
    DEFAULT_DATE_FOLDER_FORMAT,
    formatDateFolderPreview,
    validateDateFolderFormat,
  } from "./lib/settings/dateFormat";
  import FolderList from "./lib/settings/FolderList.svelte";
  import { errorText, folderDisplayName, withFolder, withoutFolder } from "./lib/settings/folders";
  import HotkeyRow from "./lib/settings/HotkeyRow.svelte";
  import SystemChecks from "./lib/settings/SystemChecks.svelte";
  import OcrLanguagesSection from "./lib/settings/OcrLanguagesSection.svelte";
  import Section, { type SectionMessage } from "./lib/settings/Section.svelte";
  import ToggleRow from "./lib/settings/ToggleRow.svelte";
  import UpdateSection from "./lib/settings/UpdateSection.svelte";
  import {
    EVENTS,
    type OcrStats,
    type OrganizeStats,
    type Settings,
    type WatchFolder,
    type WebpBatchProgress,
    type WebpOriginalPolicy,
    type WebpStats,
  } from "./lib/types";

  type SettingsTab = "general" | "folders" | "image" | "search";

  const t = ko.settings;
  const TABS: readonly { id: SettingsTab; label: string }[] = [
    { id: "general", label: t.tabs.general },
    { id: "folders", label: t.tabs.folders },
    { id: "image", label: t.tabs.image },
    { id: "search", label: t.tabs.search },
  ];

  function initialTab(): SettingsTab {
    const param = new URLSearchParams(location.search).get("tab");
    return TABS.some((tab) => tab.id === param) ? (param as SettingsTab) : "general";
  }

  let activeTab = $state<SettingsTab>(initialTab());
  let settings = $state<Settings | null>(null);
  /** 실제로 감시 중인 폴더. 저장된 목록이 비어 있으면 기본 폴더 하나가 옵니다. */
  let folders = $state<WatchFolder[]>([]);
  let launchAtLogin = $state<boolean | null>(null);
  let trayIconBusy = $state(false);
  let version = $state<string | null>(null);

  let startupMessage = $state<SectionMessage | null>(null);
  let notificationsMessage = $state<SectionMessage | null>(null);
  let foldersMessage = $state<SectionMessage | null>(null);
  let organizeMessage = $state<SectionMessage | null>(null);
  let imageMessage = $state<SectionMessage | null>(null);
  let ocrMessage = $state<SectionMessage | null>(null);

  let galleryHotkeyError = $state<string | null>(null);
  let pasteHotkeyError = $state<string | null>(null);
  let galleryRecording = $state(false);
  let pasteRecording = $state(false);
  const hotkeyRecording = $derived(galleryRecording || pasteRecording);

  let clipboardError = $state<string | null>(null);
  let foldersBusy = $state(false);
  let clipboardBusy = $state(false);
  let miniPopupBusy = false;
  let ocrBusy = false;
  let launchBusy = false;
  let webpBusy = false;
  let copyAsPngBusy = false;
  let policyBusy = false;
  let organizeSubBusy = false;

  /** 날짜 폴더 형식 입력 값 */
  let dateFormatDraft = $state(DEFAULT_DATE_FOLDER_FORMAT);
  let dateFormatBusy = $state(false);
  const dateFormatError = $derived(validateDateFolderFormat(dateFormatDraft));
  const dateFormatPreviewSub = $derived(formatDateFolderPreview(dateFormatDraft));
  const dateFormatDirty = $derived(
    settings !== null && dateFormatDraft.trim() !== settings.dateFolderFormat,
  );
  const defaultFolderName = $derived.by(() => {
    const def = folders.find((f) => f.isDefault) ?? folders[0];
    return def ? folderDisplayName(def.path) : "Screenshots";
  });

  /** 정리 통계 & 일괄 정리 */
  let organizeStats = $state<OrganizeStats | null>(null);
  let organizeConfirming = $state(false);
  let organizeRunning = $state(false);

  /** WebP 통계 & 일괄 변환 */
  let webpStats = $state<WebpStats | null>(null);
  let webpConfirming = $state(false);
  let webpCancelButton = $state<HTMLButtonElement>();
  let batchConfirming = $state(false);
  let batchRunning = $state(false);
  let batchProgress = $state<WebpBatchProgress | null>(null);
  let batchResultText = $state<string | null>(null);

  /** OCR 색인 통계. 못 불러왔으면 null. */
  let ocrStats = $state<OcrStats | null>(null);
  let ocrStatsError = $state(false);

  let mainEl = $state<HTMLElement>();
  let folderList = $state<ReturnType<typeof FolderList>>();
  let galleryHotkeyRow = $state<ReturnType<typeof HotkeyRow>>();
  let pasteHotkeyRow = $state<ReturnType<typeof HotkeyRow>>();
  let ocrLanguagesSection = $state<ReturnType<typeof OcrLanguagesSection>>();
  let tabButtons: Record<SettingsTab, HTMLButtonElement | undefined> = {
    general: undefined,
    folders: undefined,
    image: undefined,
    search: undefined,
  };

  const error = (err: unknown, fallback: string): SectionMessage => ({
    text: errorText(err, fallback),
    tone: "error",
  });

  function selectTab(next: SettingsTab) {
    if (activeTab === next) return;
    galleryHotkeyRow?.cancelRecording();
    pasteHotkeyRow?.cancelRecording();
    webpConfirming = false;
    batchConfirming = false;
    organizeConfirming = false;
    ocrLanguagesSection?.cancelConfirm(false);
    activeTab = next;
    mainEl?.scrollTo({ top: 0 });
  }

  function onTabKeydown(e: KeyboardEvent, idx: number) {
    let nextIdx: number | null = null;
    if (e.key === "ArrowRight") nextIdx = (idx + 1) % TABS.length;
    else if (e.key === "ArrowLeft") nextIdx = (idx - 1 + TABS.length) % TABS.length;
    else if (e.key === "Home") nextIdx = 0;
    else if (e.key === "End") nextIdx = TABS.length - 1;
    if (nextIdx === null) return;
    e.preventDefault();
    const target = TABS[nextIdx];
    if (!target) return;
    selectTab(target.id);
    tabButtons[target.id]?.focus();
  }

  // 저장은 한 번에 하나씩 보내고, 각 저장은 백엔드의 지금 설정 위에 바뀐 값만 얹습니다.
  // 창을 연 뒤 다른 창(첫 실행 안내 등)이나 앱이 바꾼 값을 옛 사본으로 되돌리지 않도록,
  // 저장할 때마다 백엔드에서 최신 설정을 다시 읽습니다.
  let saving: Promise<unknown> = Promise.resolve();
  function save(patch: Partial<Settings>): Promise<Settings> {
    const run = saving.then(async () => {
      if (!settings) throw t.loadFailed;
      const latest = await getSettings().catch(() => $state.snapshot(settings));
      const saved = await setSettings({ ...(latest as Settings), ...patch });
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
    void refreshOrganizeStats();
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
  async function setGalleryHotkey(next: string) {
    if (!settings) return;
    galleryHotkeyError = null;
    try {
      await save({ galleryHotkey: next });
    } catch (err) {
      galleryHotkeyError = errorText(err, t.saveFailed);
      void setHotkeySuspended(false).catch(() => undefined);
    }
  }

  async function setPasteLatestHotkey(next: string) {
    if (!settings) return;
    pasteHotkeyError = null;
    try {
      await save({ pasteLatestHotkey: next });
    } catch (err) {
      pasteHotkeyError = errorText(err, t.saveFailed);
      void setHotkeySuspended(false).catch(() => undefined);
    }
  }

  async function setMiniPopup(on: boolean) {
    if (!settings || miniPopupBusy) return;
    miniPopupBusy = true;
    notificationsMessage = null;
    settings.miniPopup = on;
    try {
      await save({ miniPopup: on });
    } catch (err) {
      if (settings) settings.miniPopup = !on;
      notificationsMessage = error(err, t.saveFailed);
    } finally {
      miniPopupBusy = false;
    }
  }

  async function setMiniPopupThumbnail(on: boolean) {
    if (!settings || miniPopupBusy) return;
    miniPopupBusy = true;
    notificationsMessage = null;
    settings.miniPopupThumbnail = on;
    try {
      await save({ miniPopupThumbnail: on });
    } catch (err) {
      if (settings) settings.miniPopupThumbnail = !on;
      notificationsMessage = error(err, t.saveFailed);
    } finally {
      miniPopupBusy = false;
    }
  }

  async function setOrganizeByDate(on: boolean) {
    if (!settings || organizeSubBusy) return;
    organizeSubBusy = true;
    organizeMessage = null;
    const prevOrganize = settings.organizeByDate;
    const prevSubfolders = settings.watchSubfolders;
    settings.organizeByDate = on;
    if (on) settings.watchSubfolders = true;
    try {
      await save({
        organizeByDate: on,
        ...(on ? { watchSubfolders: true } : {}),
      });
      void refreshOrganizeStats();
    } catch (err) {
      if (settings) {
        settings.organizeByDate = prevOrganize;
        settings.watchSubfolders = prevSubfolders;
      }
      organizeMessage = error(err, t.saveFailed);
    } finally {
      organizeSubBusy = false;
    }
  }

  async function setWatchSubfolders(on: boolean) {
    if (!settings || organizeSubBusy || settings.organizeByDate) return;
    organizeSubBusy = true;
    organizeMessage = null;
    settings.watchSubfolders = on;
    try {
      await save({ watchSubfolders: on });
      void refreshOrganizeStats();
    } catch (err) {
      if (settings) settings.watchSubfolders = !on;
      organizeMessage = error(err, t.saveFailed);
    } finally {
      organizeSubBusy = false;
    }
  }

  async function saveDateFormat() {
    if (!settings || dateFormatBusy || dateFormatError !== null || !dateFormatDirty) return;
    dateFormatBusy = true;
    organizeMessage = null;
    const next = dateFormatDraft.trim();
    try {
      const saved = await save({ dateFolderFormat: next });
      dateFormatDraft = saved.dateFolderFormat;
      organizeMessage = { text: t.dateFolderSaved, tone: "info" };
    } catch (err) {
      organizeMessage = error(err, t.saveFailed);
    } finally {
      dateFormatBusy = false;
    }
  }

  function revertDateFormat() {
    if (!settings) return;
    dateFormatDraft = settings.dateFolderFormat;
    organizeMessage = null;
  }

  async function runOrganizeExisting() {
    if (organizeRunning || !settings) return;
    organizeConfirming = false;
    organizeRunning = true;
    organizeMessage = null;
    try {
      if (dateFormatDirty && dateFormatError === null) {
        const saved = await save({ dateFolderFormat: dateFormatDraft.trim() });
        dateFormatDraft = saved.dateFolderFormat;
      }
      const res = await organizeExistingShots();
      settings = await getSettings();
      await refreshOrganizeStats();
      organizeMessage = {
        text: t.organizeDone(res.moved, res.failed),
        tone: res.failed > 0 ? "error" : "info",
      };
    } catch (err) {
      organizeMessage = error(err, t.saveFailed);
    } finally {
      organizeRunning = false;
    }
  }

  async function setClipboardCapture(on: boolean) {
    if (!settings || clipboardBusy) return;
    clipboardBusy = true;
    clipboardError = null;
    settings.clipboardCapture = on;
    try {
      await save({ clipboardCapture: on });
    } catch (err) {
      if (settings) settings.clipboardCapture = !on;
      clipboardError = errorText(err, t.saveFailed);
    } finally {
      clipboardBusy = false;
    }
  }

  async function setOcrEnabled(on: boolean) {
    if (!settings || ocrBusy) return;
    ocrBusy = true;
    ocrMessage = null;
    settings.ocrEnabled = on;
    try {
      await save({ ocrEnabled: on });
    } catch (err) {
      if (settings) settings.ocrEnabled = !on;
      ocrMessage = error(err, t.saveFailed);
    } finally {
      ocrBusy = false;
    }
  }

  async function setOcrThrottle(on: boolean) {
    if (!settings || ocrBusy) return;
    ocrBusy = true;
    ocrMessage = null;
    const prevBatterySaver = settings.batterySaver;
    settings.ocrThrottleOnBattery = on;
    settings.batterySaver = on || settings.ocrPauseOnBatterySaver;
    try {
      await save({
        ocrThrottleOnBattery: on,
        batterySaver: settings.batterySaver,
      });
    } catch (err) {
      if (settings) {
        settings.ocrThrottleOnBattery = !on;
        settings.batterySaver = prevBatterySaver;
      }
      ocrMessage = error(err, t.saveFailed);
    } finally {
      ocrBusy = false;
    }
  }

  async function setOcrPause(on: boolean) {
    if (!settings || ocrBusy) return;
    ocrBusy = true;
    ocrMessage = null;
    const prevBatterySaver = settings.batterySaver;
    settings.ocrPauseOnBatterySaver = on;
    settings.batterySaver = settings.ocrThrottleOnBattery || on;
    try {
      await save({
        ocrPauseOnBatterySaver: on,
        batterySaver: settings.batterySaver,
      });
    } catch (err) {
      if (settings) {
        settings.ocrPauseOnBatterySaver = !on;
        settings.batterySaver = prevBatterySaver;
      }
      ocrMessage = error(err, t.saveFailed);
    } finally {
      ocrBusy = false;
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

  async function refreshOcrStats() {
    try {
      ocrStats = await getOcrStats();
      ocrStatsError = false;
    } catch (err) {
      console.error(err);
      if (ocrStats === null) ocrStatsError = true;
    }
  }

  async function refreshOrganizeStats() {
    try {
      organizeStats = await getOrganizeStats();
    } catch (err) {
      console.error(err);
    }
  }

  // 켜기는 원본을 지우거나 휴지통으로 보내는 일이라 창 안에서 한 번 확인합니다. 끄기는 바로 저장합니다.
  async function setWebp(on: boolean) {
    if (!settings || webpBusy) return;
    imageMessage = null;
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
      imageMessage = error(err, t.saveFailed);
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

  async function setOriginalPolicy(e: Event) {
    if (!settings || policyBusy) return;
    const select = e.currentTarget as HTMLSelectElement;
    const next = select.value as WebpOriginalPolicy;
    const prev = settings.webpOriginalPolicy;
    if (next === prev) return;
    policyBusy = true;
    imageMessage = null;
    settings.webpOriginalPolicy = next;
    try {
      await save({ webpOriginalPolicy: next });
    } catch (err) {
      if (settings) settings.webpOriginalPolicy = prev;
      select.value = prev;
      imageMessage = error(err, t.saveFailed);
    } finally {
      policyBusy = false;
    }
  }

  async function setCopyWebpAsPng(on: boolean) {
    if (!settings || copyAsPngBusy) return;
    copyAsPngBusy = true;
    imageMessage = null;
    settings.copyWebpAsPng = on;
    try {
      await save({ copyWebpAsPng: on });
    } catch (err) {
      if (settings) settings.copyWebpAsPng = !on;
      imageMessage = error(err, t.saveFailed);
    } finally {
      copyAsPngBusy = false;
    }
  }

  async function startBatchConvert() {
    if (batchRunning || !settings) return;
    await refreshWebpStats();
    if (!webpStats || webpStats.pending === 0) return;
    batchResultText = null;
    batchConfirming = true;
  }

  async function runBatchConvert() {
    if (batchRunning) return;
    batchConfirming = false;
    batchRunning = true;
    batchProgress = null;
    batchResultText = null;
    imageMessage = null;
    try {
      const res = await convertExistingWebp();
      batchResultText = t.webpConvertNowDone(res.converted, res.skipped, res.failed, bytesLabel(res.savedBytes));
      await refreshWebpStats();
    } catch (err) {
      imageMessage = error(err, t.saveFailed);
    } finally {
      batchRunning = false;
      batchProgress = null;
    }
  }

  async function setLaunch(on: boolean) {
    if (launchAtLogin === null || launchBusy) return;
    launchBusy = true;
    startupMessage = null;
    launchAtLogin = on;
    try {
      await setLaunchAtLogin(on);
    } catch (err) {
      launchAtLogin = !on;
      startupMessage = error(err, t.saveFailed);
    } finally {
      launchBusy = false;
    }
  }

  async function setTrayIconVisible(on: boolean) {
    if (!settings || trayIconBusy) return;
    trayIconBusy = true;
    startupMessage = null;
    const previous = settings.showTrayIcon;
    settings.showTrayIcon = on;
    try {
      await save({ showTrayIcon: on });
    } catch (err) {
      if (settings) settings.showTrayIcon = previous;
      startupMessage = error(err, t.saveFailed);
    } finally {
      trayIconBusy = false;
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
      else if (batchConfirming) batchConfirming = false;
      else if (organizeConfirming) organizeConfirming = false;
      else if (ocrLanguagesSection?.cancelConfirm(true)) return;
      else close();
    }
  }

  onMount(() => {
    let shotTimer: ReturnType<typeof setTimeout> | undefined;
    let ocrTimer: ReturnType<typeof setTimeout> | undefined;
    const scheduleShotRefresh = () => {
      clearTimeout(shotTimer);
      shotTimer = setTimeout(() => {
        void refreshWebpStats();
        void refreshOcrStats();
        void refreshOrganizeStats();
      }, 300);
    };
    const unlistenShotNew = listen(EVENTS.shotNew, scheduleShotRefresh);
    const unlistenShotUpdated = listen(EVENTS.shotUpdated, scheduleShotRefresh);
    const unlistenShotRemoved = listen(EVENTS.shotRemoved, scheduleShotRefresh);
    const unlistenOcr = listen(EVENTS.indexProgress, () => {
      clearTimeout(ocrTimer);
      ocrTimer = setTimeout(() => void refreshOcrStats(), 300);
    });
    const unlistenBatch = listen<WebpBatchProgress>(EVENTS.webpBatchProgress, (e) => {
      batchProgress = e.payload;
    });
    void load();
    return () => {
      clearTimeout(shotTimer);
      clearTimeout(ocrTimer);
      void unlistenShotNew.then((off) => off()).catch(() => undefined);
      void unlistenShotUpdated.then((off) => off()).catch(() => undefined);
      void unlistenShotRemoved.then((off) => off()).catch(() => undefined);
      void unlistenOcr.then((off) => off()).catch(() => undefined);
      void unlistenBatch.then((off) => off()).catch(() => undefined);
    };
  });

  async function load() {
    const [s, f, l, v, w, o, org, h] = await Promise.allSettled([
      getSettings(),
      getWatchFolders(),
      getLaunchAtLogin(),
      appVersion(),
      getWebpStats(),
      getOcrStats(),
      getOrganizeStats(),
      getHotkeyErrors(),
    ]);
    if (w.status === "fulfilled") webpStats = w.value;
    else console.error(w.reason);
    if (o.status === "fulfilled") {
      ocrStats = o.value;
      ocrStatsError = false;
    } else {
      console.error(o.reason);
      ocrStatsError = true;
    }
    if (org.status === "fulfilled") organizeStats = org.value;
    if (h.status === "fulfilled") {
      galleryHotkeyError = h.value.gallery;
      pasteHotkeyError = h.value.pasteLatest;
    }
    if (s.status === "fulfilled") {
      settings = s.value;
      dateFormatDraft = s.value.dateFolderFormat;
    }
    if (f.status === "fulfilled") folders = f.value;
    if (l.status === "fulfilled") launchAtLogin = l.value;
    if (v.status === "fulfilled") version = v.value;

    if (s.status === "rejected") {
      // 설정이 없으면 어느 탭에서도 저장할 수 없습니다.
      startupMessage = error(s.reason, t.loadFailed);
      foldersMessage = error(s.reason, t.loadFailed);
      imageMessage = error(s.reason, t.loadFailed);
      ocrMessage = error(s.reason, t.loadFailed);
    } else if (f.status === "rejected") {
      foldersMessage = error(f.reason, t.loadFailed);
    }
    if (s.status === "fulfilled" && l.status === "rejected") startupMessage = error(l.reason, t.loadFailed);
    if (v.status === "rejected") console.error(v.reason);
  }
</script>

<svelte:window onkeydown={onKeydown} />

<div class="window-enter flex h-screen flex-col overflow-hidden rounded-[10px] border border-border bg-bg">
  <header
    class="grid h-[58px] shrink-0 grid-cols-[1fr_auto_1fr] items-center gap-[8px] border-b border-divider pr-[14px] pl-[18px]"
    data-tauri-drag-region
  >
    <div class="flex min-w-0 items-center gap-[6px] self-stretch" data-tauri-drag-region>
      <!-- 드래그 영역은 그 요소 자신에만 적용되므로 마크 SVG의 클릭은 감싸는 span이 받게 합니다. -->
      <span class="flex *:pointer-events-none" data-tauri-drag-region><Mark size={24} /></span>
      <span
        class="font-wordmark text-[20px] leading-none font-semibold tracking-[-0.02em]"
        data-tauri-drag-region
      >
        catchup
      </span>
    </div>

    <div
      role="tablist"
      aria-label={t.tabsLabel}
      class="inline-flex items-center gap-[2px] rounded-full border border-border bg-divider p-[3px]"
    >
      {#each TABS as tab, idx (tab.id)}
        {@const selected = activeTab === tab.id}
        <button
          bind:this={tabButtons[tab.id]}
          id="tab-{tab.id}"
          type="button"
          role="tab"
          aria-selected={selected}
          aria-controls="panel-{tab.id}"
          tabindex={selected ? 0 : -1}
          class={[
            "h-[28px] rounded-full px-[12px] text-[13px] whitespace-nowrap transition-colors duration-100 motion-reduce:transition-none",
            selected
              ? "bg-surface font-semibold text-text shadow-2xs"
              : "font-medium text-text-muted hover:text-text",
          ]}
          onclick={() => selectTab(tab.id)}
          onkeydown={(e) => onTabKeydown(e, idx)}
        >
          {tab.label}
        </button>
      {/each}
    </div>

    <div class="flex items-center justify-end self-stretch" data-tauri-drag-region>
      <IconButton icon="x" label={t.close} onclick={close} />
    </div>
  </header>

  <main bind:this={mainEl} class="min-h-0 flex-1 overflow-y-auto p-[20px]">
    <!-- 일반 -->
    <div
      id="panel-general"
      role="tabpanel"
      aria-labelledby="tab-general"
      hidden={activeTab !== "general"}
      class={activeTab === "general" ? "flex flex-col gap-[20px]" : "hidden"}
    >
      <Section id="windows-system" title={t.startupTitle} message={startupMessage}>
        <ToggleRow
          id="launch-at-login"
          label={t.launchAtLogin}
          caption={t.launchAtLoginCaption}
          checked={launchAtLogin ?? false}
          disabled={launchAtLogin === null}
          onchange={setLaunch}
        />
        <div class="mx-[16px] border-t border-divider"></div>
        <ToggleRow
          id="show-tray-icon"
          label={t.showTrayIcon}
          caption={t.showTrayIconCaption}
          checked={settings?.showTrayIcon ?? false}
          disabled={settings === null || trayIconBusy}
          onchange={setTrayIconVisible}
        />
      </Section>

      <Section id="system-check" title={t.systemCheckTitle}>
        <SystemChecks />
      </Section>

      <div class="flex flex-col gap-[8px]">
        <Section id="hotkey" title={t.hotkeyTitle}>
          <HotkeyRow
            bind:this={galleryHotkeyRow}
            id="gallery-hotkey"
            label={t.hotkeyGallery}
            caption={t.hotkeyGalleryCaption}
            value={settings?.galleryHotkey ?? ""}
            disabled={settings === null}
            error={galleryHotkeyError}
            bind:recording={galleryRecording}
            onstartrecord={() => pasteHotkeyRow?.cancelRecording()}
            onchange={setGalleryHotkey}
          />
          <div class="mx-[16px] border-t border-divider"></div>
          <HotkeyRow
            bind:this={pasteHotkeyRow}
            id="paste-latest-hotkey"
            label={t.hotkeyPasteLatest}
            caption={t.hotkeyPasteLatestCaption}
            value={settings?.pasteLatestHotkey ?? ""}
            disabled={settings === null}
            error={pasteHotkeyError}
            bind:recording={pasteRecording}
            onstartrecord={() => galleryHotkeyRow?.cancelRecording()}
            onchange={setPasteLatestHotkey}
          />
        </Section>
        <p class="m-0 px-[4px] text-[12px] leading-[17px] text-text-muted">{t.hotkeyHint}</p>
      </div>

      <Section id="notifications" title={t.notificationsTitle} message={notificationsMessage}>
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
          id="mini-popup-thumbnail"
          label={t.miniPopupThumbnail}
          caption={t.miniPopupThumbnailCaption}
          checked={settings?.miniPopupThumbnail ?? false}
          disabled={settings === null || !settings.miniPopup}
          onchange={setMiniPopupThumbnail}
        />
      </Section>

      <UpdateSection
        {version}
        autoCheck={settings?.autoUpdateCheck ?? false}
        disabled={settings === null}
        onautocheck={setAutoUpdateCheck}
      />

      <p class="m-0 pt-[4px] text-center text-[12px] text-text-muted tabular-nums">{t.footer(version)}</p>
    </div>

    <!-- 폴더 -->
    <div
      id="panel-folders"
      role="tabpanel"
      aria-labelledby="tab-folders"
      hidden={activeTab !== "folders"}
      class={activeTab === "folders" ? "flex flex-col gap-[20px]" : "hidden"}
    >
      <div class="flex flex-col gap-[8px]">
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
        <p class="m-0 px-[4px] text-[12px] leading-[17px] text-text-muted">{t.foldersEditedNote}</p>
      </div>

      <Section id="organize" title={t.organizeTitle} message={organizeMessage}>
        <ToggleRow
          id="organize-by-date"
          label={t.organizeByDate}
          caption={t.organizeByDateCaption}
          checked={settings?.organizeByDate ?? false}
          disabled={settings === null}
          onchange={setOrganizeByDate}
        />

        <div class="mx-[16px] border-t border-divider"></div>
        <div class="flex flex-col gap-[10px] px-[16px] py-[13px]">
          <div class="flex items-center justify-between gap-[16px]">
            <label for="date-folder-format" class="shrink-0 text-[14px]">{t.dateFolderFormat}</label>
            <input
              id="date-folder-format"
              type="text"
              maxlength={64}
              spellcheck="false"
              placeholder={t.dateFolderPlaceholder}
              disabled={settings === null || dateFormatBusy}
              bind:value={dateFormatDraft}
              onkeydown={(e) => {
                if (e.key === "Enter" && dateFormatDirty && dateFormatError === null) {
                  e.preventDefault();
                  void saveDateFormat();
                }
              }}
              class={[
                "h-[30px] w-[240px] rounded-[7px] border bg-bg px-[10px] text-[13px] outline-none",
                dateFormatError ? "border-tomato" : "border-border focus:border-tomato",
              ]}
            />
          </div>

          {#if dateFormatError}
            <p class="m-0 text-[12px] text-tomato-text" role="alert">{dateFormatError}</p>
          {:else if dateFormatPreviewSub}
            <div class="flex items-center justify-between gap-[12px] text-[12px] text-text-muted">
              <span class="shrink-0">{t.dateFolderPreview}</span>
              <span
                class="min-w-0 truncate tabular-nums"
                title="{defaultFolderName}\{dateFormatPreviewSub}\{t.dateFolderSampleFile}"
              >
                {defaultFolderName}\{dateFormatPreviewSub}\{t.dateFolderSampleFile}
              </span>
            </div>
          {/if}

          <div class="flex items-center gap-[8px]">
            <button
              type="button"
              disabled={!dateFormatDirty || dateFormatError !== null || dateFormatBusy}
              class="inline-flex h-[28px] items-center rounded-[7px] border border-border bg-bg px-[10px] text-[12px] font-medium transition-colors duration-100 hover:bg-divider active:bg-border disabled:cursor-default disabled:opacity-40 motion-reduce:transition-none"
              onclick={() => void saveDateFormat()}
            >
              {t.dateFolderSave}
            </button>
            <button
              type="button"
              disabled={!dateFormatDirty || dateFormatBusy}
              class="inline-flex h-[28px] items-center rounded-[7px] border border-border bg-bg px-[10px] text-[12px] font-medium transition-colors duration-100 hover:bg-divider active:bg-border disabled:cursor-default disabled:opacity-40 motion-reduce:transition-none"
              onclick={revertDateFormat}
            >
              {t.dateFolderRevert}
            </button>
          </div>
        </div>

        <div class="mx-[16px] border-t border-divider"></div>
        <ToggleRow
          id="watch-subfolders"
          label={t.watchSubfolders}
          caption={settings?.organizeByDate ? t.watchSubfoldersForcedNote : t.watchSubfoldersCaption}
          checked={(settings?.watchSubfolders ?? false) || (settings?.organizeByDate ?? false)}
          disabled={settings === null || (settings?.organizeByDate ?? false)}
          onchange={setWatchSubfolders}
        />

        <div class="mx-[16px] border-t border-divider"></div>
        <div class="px-[16px] py-[13px]">
          <div class="flex items-center justify-between gap-[16px]">
            <span class="text-[14px]">{t.unorganizedLabel}</span>
            <span class="text-[13px] text-text-muted tabular-nums" aria-live="polite">
              {organizeStats === null ? "—" : t.unorganizedCount(organizeStats.unorganized)}
            </span>
          </div>
          {#if organizeConfirming}
            <div class="mt-[10px] flex flex-col gap-[8px]" role="group" aria-labelledby="organize-confirm-text">
              <p id="organize-confirm-text" class="m-0 text-[13px]" aria-live="polite">
                {t.organizeConfirm(organizeStats?.unorganized ?? 0)}
              </p>
              <div class="flex justify-end gap-[8px]">
                <button
                  type="button"
                  class="h-[30px] rounded-lg border border-border px-3 text-[13px] font-medium transition-colors duration-100 hover:bg-divider active:bg-border motion-reduce:transition-none"
                  onclick={() => (organizeConfirming = false)}
                >
                  {t.webpCancel}
                </button>
                <button
                  type="button"
                  class="h-[30px] rounded-lg bg-tomato px-3 text-[13px] font-bold whitespace-nowrap text-on-tomato transition-opacity duration-100 hover:opacity-90 active:opacity-80"
                  onclick={() => void runOrganizeExisting()}
                >
                  {t.organizeConfirmButton}
                </button>
              </div>
            </div>
          {:else}
            <div class="mt-[10px]">
              <button
                type="button"
                disabled={settings === null ||
                  organizeRunning ||
                  !organizeStats ||
                  organizeStats.unorganized === 0 ||
                  dateFormatError !== null}
                class="inline-flex h-[30px] items-center rounded-[8px] border border-border bg-bg px-[10px] text-[13px] font-medium transition-colors duration-100 hover:bg-divider active:bg-border disabled:cursor-default disabled:opacity-45 motion-reduce:transition-none"
                onclick={() => (organizeConfirming = true)}
              >
                {organizeRunning ? t.organizeRunning : t.organizeNowButton(organizeStats?.unorganized ?? 0)}
              </button>
            </div>
          {/if}
        </div>
      </Section>
    </div>

    <!-- 이미지 -->
    <div
      id="panel-image"
      role="tabpanel"
      aria-labelledby="tab-image"
      hidden={activeTab !== "image"}
      class={activeTab === "image" ? "flex flex-col gap-[20px]" : "hidden"}
    >
      <div class="flex flex-col gap-[8px]">
        <Section id="webp" title={t.webpTitle} message={imageMessage}>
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
                {t.webpConfirm(webpStats?.pending ?? 0, settings?.webpOriginalPolicy ?? "trash")}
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
          {/if}

          <div class="mx-[16px] border-t border-divider"></div>
          <div class="flex items-center justify-between gap-[16px] px-[16px] py-[12px]">
            <label for="webp-original-policy" class="text-[14px]">{t.webpOriginalPolicyLabel}</label>
            <select
              id="webp-original-policy"
              value={settings?.webpOriginalPolicy ?? "trash"}
              disabled={settings === null}
              onchange={setOriginalPolicy}
              class="h-[30px] rounded-[7px] border border-border bg-bg px-[10px] text-[13px] text-text outline-none focus:border-tomato disabled:opacity-50"
            >
              <option value="trash">{t.webpOriginalTrash}</option>
              <option value="delete">{t.webpOriginalDelete}</option>
            </select>
          </div>

          <div class="mx-[16px] border-t border-divider"></div>
          <ToggleRow
            id="copy-webp-as-png"
            label={t.copyWebpAsPng}
            caption={t.copyWebpAsPngCaption}
            checked={settings?.copyWebpAsPng ?? true}
            disabled={settings === null}
            onchange={setCopyWebpAsPng}
          />

          <div class="mx-[16px] border-t border-divider"></div>
          <div class="flex items-center justify-between gap-[16px] px-[16px] py-[13px]">
            <span class="text-[14px]">{t.webpConvertedLabel}</span>
            <span class="text-[13px] text-text-muted tabular-nums" aria-live="polite">
              {#if webpStats === null}
                —
              {:else if webpStats.converted > 0}
                {t.webpConvertedValue(webpStats.converted, bytesLabel(webpStats.savedBytes))}
              {:else}
                {t.noneValue}
              {/if}
            </span>
          </div>

          <div class="mx-[16px] border-t border-divider"></div>
          <div class="px-[16px] py-[13px]">
            <div class="flex items-center justify-between gap-[16px]">
              <span class="text-[14px]">{t.webpPendingLabel}</span>
              <span class="text-[13px] text-text-muted tabular-nums" aria-live="polite">
                {#if webpStats === null}
                  —
                {:else if webpStats.pending > 0}
                  {t.webpPendingValue(webpStats.pending)}
                {:else}
                  {t.noneValue}
                {/if}
              </span>
            </div>

            {#if batchConfirming}
              <div class="mt-[10px] flex flex-col gap-[8px]" role="group" aria-labelledby="webp-batch-confirm-text">
                <p id="webp-batch-confirm-text" class="m-0 text-[13px]" aria-live="polite">
                  {t.webpConvertNowConfirm(webpStats?.pending ?? 0, settings?.webpOriginalPolicy ?? "trash")}
                </p>
                <div class="flex justify-end gap-[8px]">
                  <button
                    type="button"
                    class="h-[30px] rounded-lg border border-border px-3 text-[13px] font-medium transition-colors duration-100 hover:bg-divider active:bg-border motion-reduce:transition-none"
                    onclick={() => (batchConfirming = false)}
                  >
                    {t.webpCancel}
                  </button>
                  <button
                    type="button"
                    class="h-[30px] rounded-lg bg-tomato px-3 text-[13px] font-bold whitespace-nowrap text-on-tomato transition-opacity duration-100 hover:opacity-90 active:opacity-80"
                    onclick={() => void runBatchConvert()}
                  >
                    {t.webpConfirmButton}
                  </button>
                </div>
              </div>
            {:else}
              <div class="mt-[10px] flex items-center gap-[10px]">
                <button
                  type="button"
                  disabled={settings === null || batchRunning || !webpStats || webpStats.pending === 0}
                  class="inline-flex h-[30px] items-center rounded-[8px] border border-border bg-bg px-[10px] text-[13px] font-medium transition-colors duration-100 hover:bg-divider active:bg-border disabled:cursor-default disabled:opacity-45 motion-reduce:transition-none"
                  onclick={() => void startBatchConvert()}
                >
                  {#if batchRunning}
                    {batchProgress
                      ? t.webpConvertNowProgress(batchProgress.done, batchProgress.total)
                      : t.webpConvertNowRunning}
                  {:else}
                    {t.webpConvertNowButton}
                  {/if}
                </button>
                {#if batchResultText}
                  <span class="min-w-0 truncate text-[12px] text-text-muted tabular-nums" aria-live="polite">
                    {batchResultText}
                  </span>
                {/if}
              </div>
            {/if}
          </div>
        </Section>
        <p class="m-0 px-[4px] text-[12px] leading-[17px] text-text-muted">
          {settings?.webpOriginalPolicy === "delete" ? t.webpNoteDelete : t.webpNoteTrash}
        </p>
      </div>

      <Section
        id="clipboard"
        title={t.clipboardTitle}
        message={clipboardError ? { text: clipboardError, tone: "error" } : null}
      >
        <ToggleRow
          id="clipboard-capture"
          label={t.clipboardCapture}
          caption={t.clipboardCaptureCaption}
          checked={settings?.clipboardCapture ?? false}
          disabled={settings === null || clipboardBusy}
          onchange={setClipboardCapture}
        />
      </Section>
    </div>

    <!-- 검색 -->
    <div
      id="panel-search"
      role="tabpanel"
      aria-labelledby="tab-search"
      hidden={activeTab !== "search"}
      class={activeTab === "search" ? "flex flex-col gap-[20px]" : "hidden"}
    >
      <Section id="ocr" title={t.ocrTitle} message={ocrMessage}>
        <ToggleRow
          id="ocr-enabled"
          label={t.ocrEnabled}
          caption={t.ocrEnabledCaption}
          checked={settings?.ocrEnabled ?? true}
          disabled={settings === null}
          onchange={setOcrEnabled}
        />

        <div class="mx-[16px] border-t border-divider"></div>
        <div class="flex items-center justify-between gap-[16px] px-[16px] py-[13px]">
          <span class="text-[14px]">{t.ocrIndexLabel}</span>
          <span class="text-[13px] text-text-muted tabular-nums" aria-live="polite">
            {#if ocrStats}
              {t.ocrIndexStats(ocrStats.total, ocrStats.done, ocrStats.pending)}
            {:else if ocrStatsError}
              <span class="text-tomato-text">{t.ocrIndexFailed}</span>
            {:else}
              {t.ocrIndexLoading}
            {/if}
          </span>
        </div>

        <div class="mx-[16px] border-t border-divider"></div>
        <ToggleRow
          id="ocr-throttle-on-battery"
          label={t.ocrThrottleOnBattery}
          caption={t.ocrThrottleOnBatteryCaption}
          checked={settings?.ocrThrottleOnBattery ?? true}
          disabled={settings === null || !settings.ocrEnabled}
          onchange={setOcrThrottle}
        />

        <div class="mx-[16px] border-t border-divider"></div>
        <ToggleRow
          id="ocr-pause-on-battery-saver"
          label={t.ocrPauseOnBatterySaver}
          caption={t.ocrPauseOnBatterySaverCaption}
          checked={settings?.ocrPauseOnBatterySaver ?? true}
          disabled={settings === null || !settings.ocrEnabled}
          onchange={setOcrPause}
        />
      </Section>

      <OcrLanguagesSection bind:this={ocrLanguagesSection} active={activeTab === "search"} />
    </div>
  </main>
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
