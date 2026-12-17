<script lang="ts">
  // Windows 시스템 옵션 점검 행 묶음(온보딩·설정 창 공용). 읽기 전용이며 못 읽어도(알 수 없음) 아무것도 막지 않습니다.
  // 창이 다시 포커스를 받으면(Windows 설정을 고치고 돌아온 때) 자동으로 다시 확인합니다.
  import { onMount } from "svelte";
  import { ko } from "../i18n/ko";
  import type { SystemCheckState, SystemChecks, SystemSettingsPage } from "../types";
  import { errorText } from "./folders";
  import { getSystemChecks, openSystemSettings } from "./api";

  const t = ko.onboarding;

  let checks = $state<SystemChecks | null>(null);
  let error = $state<string | null>(null);

  async function refresh() {
    try {
      checks = await getSystemChecks();
    } catch {
      checks = { printScreenSnipping: "unknown", notifications: "unknown" };
    }
  }

  async function open(page: SystemSettingsPage) {
    error = null;
    try {
      await openSystemSettings(page);
    } catch (err) {
      error = errorText(err, t.systemOpenFailed);
    }
  }

  const label = (state: SystemCheckState) =>
    state === "on" ? t.systemOn : state === "off" ? t.systemOff : t.systemUnknown;

  const rows = $derived([
    {
      id: "print-screen",
      title: t.printScreenTitle,
      caption: t.printScreenCaption,
      state: checks?.printScreenSnipping ?? "unknown",
      // PrtSc가 캡처 도구를 열면 Catchup의 Win+PrtSc 흐름과 헷갈리기 쉬워 알려 줍니다.
      attention: checks?.printScreenSnipping === "on",
      page: "ms-settings:easeofaccess-keyboard" as SystemSettingsPage,
    },
    {
      id: "notifications",
      title: t.notificationsTitle,
      caption: t.notificationsCaption,
      state: checks?.notifications ?? "unknown",
      attention: checks?.notifications === "off",
      page: "ms-settings:notifications" as SystemSettingsPage,
    },
  ]);

  onMount(() => {
    void refresh();
    const onFocus = () => void refresh();
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  });
</script>

<ul class="m-0 flex list-none flex-col p-0">
  {#each rows as row (row.id)}
    <li class="flex items-start gap-[12px] border-b border-divider px-[16px] py-[14px]">
      <div class="min-w-0 flex-1">
        <p class="m-0 flex items-center gap-[8px] text-[14px] font-medium">
          <span>{row.title}</span>
          <span
            class={[
              "inline-flex h-[20px] shrink-0 items-center rounded-full border px-[8px] text-[11px] font-medium",
              row.attention ? "border-tomato text-tomato-text" : "border-border text-text-muted",
            ]}
          >
            {label(row.state)}
          </span>
        </p>
        <p class="m-0 mt-[3px] text-[12px] leading-[1.5] text-text-muted">{row.caption}</p>
      </div>
      <button
        type="button"
        class="h-[28px] shrink-0 rounded-lg border border-border px-[10px] text-[12px] font-medium transition-colors duration-100 hover:bg-divider active:bg-border motion-reduce:transition-none"
        onclick={() => open(row.page)}
      >
        {t.systemOpen}
      </button>
    </li>
  {/each}
  <li class="px-[16px] py-[14px]">
    <p class="m-0 text-[14px] font-medium">{t.snipSaveTitle}</p>
    <p class="m-0 mt-[3px] text-[12px] leading-[1.5] text-text-muted">{t.snipSaveCaption}</p>
  </li>
</ul>
<div class="flex items-center justify-between gap-[12px] border-t border-divider px-[16px] py-[10px]">
  <span class="min-w-0 text-[12px] text-tomato-text" role={error ? "alert" : undefined}>{error ?? ""}</span>
  <button
    type="button"
    class="h-[28px] shrink-0 rounded-lg border border-border px-[10px] text-[12px] font-medium transition-colors duration-100 hover:bg-divider active:bg-border motion-reduce:transition-none"
    onclick={refresh}
  >
    {t.systemRecheck}
  </button>
</div>
