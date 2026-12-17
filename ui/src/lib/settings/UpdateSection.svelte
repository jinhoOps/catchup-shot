<script lang="ts">
  // 설정 창 "업데이트" 섹션 (DESIGN.md §6-4 행 스타일): 지금 버전과 상태 + 확인/설치 버튼, 자동 확인 스위치.
  // 팝업은 띄우지 않고 상태는 이 섹션 안의 문구로만 보여 줍니다.
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { ko } from "../i18n/ko";
  import { EVENTS, type UpdateInfo } from "../types";
  import { checkUpdate, getPendingUpdate, installUpdate } from "./api";
  import { errorText } from "./folders";
  import Section, { type SectionMessage } from "./Section.svelte";
  import ToggleRow from "./ToggleRow.svelte";

  let {
    version,
    autoCheck,
    disabled = false,
    onautocheck,
  }: {
    /** 지금 버전. 못 읽었으면 null */
    version: string | null;
    autoCheck: boolean;
    /** 설정을 못 읽었으면 스위치를 막습니다. */
    disabled?: boolean;
    onautocheck: (next: boolean) => Promise<void>;
  } = $props();

  const t = ko.settings;

  /** idle: 아직 모름, latest: 확인했고 최신, found: 새 버전 있음 */
  let status = $state<"idle" | "checking" | "latest" | "found" | "installing">("idle");
  let found = $state<UpdateInfo | null>(null);
  let message = $state<SectionMessage | null>(null);
  let autoBusy = false;

  const caption = $derived.by(() => {
    switch (status) {
      case "checking":
        return t.updateChecking;
      case "latest":
        return t.updateUpToDate;
      case "installing":
        return t.updateInstalling;
      case "found":
        return found ? t.updateFound(found.version) : t.updateIdle;
      default:
        return t.updateIdle;
    }
  });

  function show(info: UpdateInfo | null) {
    found = info;
    status = info ? "found" : "latest";
  }

  async function check() {
    if (status === "checking" || status === "installing") return;
    message = null;
    const before = status;
    status = "checking";
    try {
      show(await checkUpdate());
    } catch (err) {
      status = before;
      message = { text: errorText(err, t.updateCheckFailed), tone: "error" };
    }
  }

  async function install() {
    if (status !== "found") return;
    message = null;
    status = "installing";
    try {
      // 성공하면 설치 프로그램이 뜨고 앱이 끝나 여기로 돌아오지 않습니다.
      await installUpdate();
    } catch (err) {
      status = "found";
      message = { text: errorText(err, t.updateInstallFailed), tone: "error" };
    }
  }

  async function setAuto(on: boolean) {
    if (autoBusy) return;
    autoBusy = true;
    message = null;
    try {
      await onautocheck(on);
    } catch (err) {
      message = { text: errorText(err, t.saveFailed), tone: "error" };
    } finally {
      autoBusy = false;
    }
  }

  onMount(() => {
    // 시작할 때 자동 확인한 결과가 있으면 바로 보여 주고, 창이 열려 있는 동안 찾으면 이벤트로 받습니다.
    getPendingUpdate()
      .then((info) => {
        if (info && status === "idle") show(info);
      })
      .catch((err: unknown) => console.error(err));
    const unlisten = listen<UpdateInfo>(EVENTS.updateAvailable, (e) => {
      if (status !== "installing") show(e.payload);
    });
    return () => void unlisten.then((off) => off()).catch(() => undefined);
  });
</script>

<Section id="update" title={t.updateTitle} {message}>
  <div class="flex items-center gap-[16px] px-[16px] py-[14px]">
    <div class="min-w-0 flex-1">
      <p class="m-0 text-[14px] tabular-nums">{t.updateCurrent(version)}</p>
      <p class="m-0 mt-[2px] text-[12px] text-text-muted tabular-nums" aria-live="polite">{caption}</p>
    </div>
    {#if status === "found" || status === "installing"}
      <button
        type="button"
        class="h-[30px] shrink-0 rounded-[6px] bg-tomato px-3 text-[13px] font-bold whitespace-nowrap text-on-tomato transition-opacity duration-100 hover:opacity-90 active:opacity-80 disabled:opacity-50"
        disabled={status === "installing"}
        onclick={install}
      >
        {t.updateInstall}
      </button>
    {:else}
      <button
        type="button"
        class="h-[30px] shrink-0 rounded-[6px] border border-border px-3 text-[13px] font-medium whitespace-nowrap transition-colors duration-100 hover:bg-divider active:bg-border disabled:opacity-50 motion-reduce:transition-none"
        disabled={status === "checking"}
        onclick={check}
      >
        {t.updateCheck}
      </button>
    {/if}
  </div>
  <div class="mx-[16px] border-t border-divider"></div>
  <ToggleRow
    id="auto-update-check"
    label={t.autoUpdateCheck}
    caption={t.autoUpdateCheckCaption}
    checked={autoCheck}
    {disabled}
    onchange={setAuto}
  />
</Section>
