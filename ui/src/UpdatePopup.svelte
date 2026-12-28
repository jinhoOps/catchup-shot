<script lang="ts">
  // 업데이트 팝업(DESIGN.md §6-3): 트레이에서 확인해 받아 둔 새 버전을 알리고, "업데이트"를 눌러야 설치합니다.
  // 닫기: X / Esc / 30초(포인터가 위에 있거나 설치 중이면 멈춤). 닫아도 트레이 메뉴에 "업데이트 설치 (v…)"가 남습니다.
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { onMount } from "svelte";
  import IconButton from "./lib/components/IconButton.svelte";
  import Mark from "./lib/components/Mark.svelte";
  import { ko } from "./lib/i18n/ko";
  import { Countdown } from "./lib/popup/countdown";
  import { getPendingUpdate, installUpdate } from "./lib/settings/api";
  import { errorText } from "./lib/settings/folders";

  const AUTO_CLOSE_MS = 30_000;
  const t = ko.updatePopup;

  let version = $state<string | null>(null);
  let installing = $state(false);
  let error = $state<string | null>(null);

  const countdown = new Countdown(AUTO_CLOSE_MS, close);

  function close() {
    countdown.stop();
    getCurrentWindow()
      .close()
      .catch((err) => console.error("update popup close failed", err));
  }

  async function install() {
    if (installing || !version) return;
    installing = true;
    error = null;
    countdown.hold("install");
    try {
      // 성공하면 설치 프로그램이 뜨고 앱이 끝나 여기로 돌아오지 않습니다.
      await installUpdate();
    } catch (err) {
      error = errorText(err, ko.settings.updateInstallFailed);
    } finally {
      installing = false;
      countdown.release("install");
    }
  }

  onMount(() => {
    countdown.restart();
    getPendingUpdate()
      .then((info) => {
        if (info) version = info.version;
        else close();
      })
      .catch((err) => {
        console.error("get_pending_update failed", err);
        close();
      });
    return () => countdown.stop();
  });
</script>

<svelte:window onkeydown={(e) => e.key === "Escape" && !installing && close()} />

<div
  class="flex h-screen items-center gap-2 overflow-hidden rounded-[8px] border border-border bg-bg pr-1.5 pl-3 select-none"
  role="dialog"
  aria-label={version ? t.title(version) : ko.settings.updateTitle}
  tabindex="-1"
  onpointerenter={() => countdown.hold("hover")}
  onpointerleave={() => countdown.release("hover")}
>
  <Mark size={28} />
  <div class="min-w-0 flex-1">
    <p class="m-0 truncate text-[13px] leading-[17px] font-bold tabular-nums">{version ? t.title(version) : ""}</p>
    <p
      class={["m-0 mt-[1px] truncate text-[11px] leading-[15px]", error ? "text-tomato-text" : "text-text-muted"]}
      title={error}
      aria-live="polite"
    >
      {error ?? (installing ? t.installing : t.hint)}
    </p>
  </div>
  <button
    type="button"
    class="h-[30px] shrink-0 rounded-[6px] bg-tomato px-3 text-[13px] font-bold whitespace-nowrap text-on-tomato transition-opacity duration-100 hover:opacity-90 active:opacity-80 disabled:opacity-50"
    disabled={installing || !version}
    onclick={install}
  >
    {t.install}
  </button>
  <IconButton icon="x" iconSize={16} label={t.later} disabled={installing} onclick={close} />
</div>
