<script lang="ts">
  // 설정 창 검색 탭 "OCR 언어" 섹션: 탭을 처음 열 때만 설치된 언어 팩을 조회하고 설치·삭제 진행률을 보여 줍니다.
  import { onMount, tick } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { ko } from "../i18n/ko";
  import { EVENTS, type OcrInstallProgress, type OcrLanguage } from "../types";
  import { getOcrLanguages, installOcrLanguage, removeOcrLanguage } from "./api";
  import { errorText } from "./folders";
  import Section from "./Section.svelte";

  let { active }: { active: boolean } = $props();

  const t = ko.settings;

  type BusyAction = { tag: string; action: "install" | "remove" };

  let loading = $state(false);
  let loadError = $state<string | null>(null);
  let languages = $state<OcrLanguage[] | null>(null);
  let busy = $state<BusyAction | null>(null);
  let busyPercent = $state<number | null>(null);
  let confirmingRemoveTag = $state<string | null>(null);
  let cancelButton = $state<HTMLButtonElement>();
  let actionErrors = $state<Record<string, string>>({});

  const installedCount = $derived(languages ? languages.filter((lang) => lang.installed).length : 0);

  async function refresh() {
    loading = true;
    loadError = null;
    try {
      languages = await getOcrLanguages();
    } catch (err) {
      loadError = errorText(err, t.ocrLanguagesLoadFailed);
    } finally {
      loading = false;
    }
  }

  $effect(() => {
    if (active && languages === null && !loading && !loadError) {
      void refresh();
    }
  });

  function shortReason(err: unknown): string {
    const raw = errorText(err, t.ocrLanguagesLoadFailed);
    return raw.length > 48 ? `${raw.slice(0, 47)}…` : raw;
  }

  /** 열려 있는 언어 팩 삭제 확인을 닫습니다. 닫았으면 true를 돌려줍니다. */
  export function cancelConfirm(restoreFocus = true): boolean {
    if (confirmingRemoveTag === null) return false;
    const tag = confirmingRemoveTag;
    confirmingRemoveTag = null;
    if (restoreFocus) {
      document.getElementById(`ocr-remove-${tag}`)?.focus();
    }
    return true;
  }

  async function requestRemove(tag: string) {
    if (busy !== null) return;
    confirmingRemoveTag = tag;
    await tick();
    cancelButton?.focus();
  }

  async function runAction(tag: string, action: "install" | "remove", call: () => Promise<void>) {
    if (busy !== null) return;
    confirmingRemoveTag = null;
    busy = { tag, action };
    busyPercent = null;
    const nextErrors = { ...actionErrors };
    delete nextErrors[tag];
    actionErrors = nextErrors;
    try {
      await call();
      languages = await getOcrLanguages();
      // UAC 취소 등으로 변경 없이 돌아온 경우에는 오류를 남기지 않고 대기 상태로 돌립니다.
    } catch (err) {
      actionErrors = { ...actionErrors, [tag]: shortReason(err) };
    } finally {
      busy = null;
      busyPercent = null;
    }
  }

  const addLanguage = (tag: string) => runAction(tag, "install", () => installOcrLanguage(tag));
  const removeLanguage = (tag: string) => runAction(tag, "remove", () => removeOcrLanguage(tag));

  onMount(() => {
    const unlisten = listen<OcrInstallProgress>(EVENTS.ocrInstallProgress, (e) => {
      if (e.payload.tag === busy?.tag) {
        busyPercent = e.payload.percent;
      }
    });
    return () => {
      void unlisten.then((off) => off()).catch(() => undefined);
    };
  });
</script>

<Section id="ocr-languages" title={t.ocrLanguages}>
  <p class="m-0 px-[16px] pt-[12px] pb-[10px] text-[12px] text-text-muted">{t.ocrLanguagesCaption}</p>

  {#if loading && languages === null}
    <p class="m-0 border-t border-divider px-[16px] py-[14px] text-[12px] text-text-muted">
      {t.ocrLanguagesLoading}
    </p>
  {:else if loadError && languages === null}
    <div class="flex items-center justify-between gap-[12px] border-t border-divider px-[16px] py-[14px]">
      <p class="m-0 text-[12px] text-tomato-text">{loadError}</p>
      <button
        type="button"
        class="text-[12px] font-medium text-tomato-text hover:underline"
        onclick={() => void refresh()}
      >
        {t.ocrRetry}
      </button>
    </div>
  {:else if languages}
    <ul class="m-0 list-none border-t border-divider p-0">
      {#each languages as lang (lang.tag)}
        {@const name = t.ocrLangNames[lang.tag] ?? lang.tag}
        {@const removable = lang.installed && !lang.primary && installedCount > 1}
        <li class="border-b border-divider last:border-b-0">
          <div class="flex min-h-[42px] items-center justify-between gap-[12px] px-[16px] py-[8px] text-[13px]">
            <div class="flex min-w-0 items-center gap-[6px]">
              <span>{name}</span>
              {#if lang.primary}
                <span
                  class="shrink-0 rounded-[4px] bg-divider px-[6px] py-[1px] text-[11px] font-medium text-text-muted"
                  title={t.ocrPrimaryTitle}
                >
                  {t.ocrPrimaryBadge}
                </span>
              {/if}
            </div>
            {#if busy?.tag === lang.tag}
              <div
                class="flex min-w-[132px] flex-col items-end gap-[5px]"
                role="progressbar"
                aria-label={name}
                aria-valuemin={0}
                aria-valuemax={100}
                aria-valuenow={busyPercent ?? undefined}
              >
                <span class="text-[12px] text-text-muted tabular-nums" aria-live="polite">
                  {#if busy.action === "remove"}
                    {busyPercent !== null ? t.ocrRemovingPercent(busyPercent) : t.ocrRemoving}
                  {:else}
                    {busyPercent !== null ? t.ocrInstallingPercent(busyPercent) : t.ocrInstalling}
                  {/if}
                </span>
                <div class="h-[4px] w-[120px] overflow-hidden rounded-full bg-divider">
                  {#if busyPercent !== null}
                    <div
                      class="h-full rounded-full bg-tomato transition-[width] duration-150 motion-reduce:transition-none"
                      style="width: {busyPercent}%"
                    ></div>
                  {:else}
                    <div class="ocr-indeterminate h-full w-[42%] rounded-full bg-tomato"></div>
                  {/if}
                </div>
              </div>
            {:else if lang.installed}
              {#if removable}
                <div class="flex items-center gap-[8px]">
                  {#if actionErrors[lang.tag]}
                    <span class="max-w-[200px] truncate text-[12px] text-tomato-text" title={actionErrors[lang.tag]}>
                      {t.ocrInstallFailed(actionErrors[lang.tag])}
                    </span>
                  {/if}
                  <span class="text-[12px] text-text-muted">{t.ocrInstalled}</span>
                  <button
                    id="ocr-remove-{lang.tag}"
                    type="button"
                    disabled={busy !== null || confirmingRemoveTag === lang.tag}
                    aria-label={t.ocrRemoveAria(name)}
                    class="rounded-[4px] px-[6px] py-[2px] text-[12px] font-medium text-text-muted transition-colors duration-100 hover:bg-tomato-soft hover:text-tomato-text disabled:cursor-default disabled:opacity-40 motion-reduce:transition-none"
                    onclick={() => void requestRemove(lang.tag)}
                  >
                    {t.ocrRemove}
                  </button>
                </div>
              {:else}
                <span
                  class="text-[12px] text-text-muted"
                  title={!lang.primary && installedCount <= 1 ? t.ocrLastLanguageTitle : undefined}
                >
                  {t.ocrInstalled}
                </span>
              {/if}
            {:else}
              <div class="flex items-center gap-[8px]">
                {#if actionErrors[lang.tag]}
                  <span class="max-w-[240px] truncate text-[12px] text-tomato-text" title={actionErrors[lang.tag]}>
                    {t.ocrInstallFailed(actionErrors[lang.tag])}
                  </span>
                {/if}
                <button
                  type="button"
                  disabled={busy !== null}
                  aria-label={t.ocrAddAria(name)}
                  class="rounded-[4px] px-[6px] py-[2px] text-[12px] font-medium text-tomato-text hover:bg-tomato-soft disabled:cursor-default disabled:opacity-40"
                  onclick={() => void addLanguage(lang.tag)}
                >
                  {t.ocrAdd}
                </button>
              </div>
            {/if}
          </div>

          {#if removable && confirmingRemoveTag === lang.tag && busy === null}
            <div
              class="flex flex-col gap-[8px] px-[16px] pt-[2px] pb-[12px]"
              role="group"
              aria-labelledby="ocr-remove-confirm-{lang.tag}"
            >
              <p id="ocr-remove-confirm-{lang.tag}" class="m-0 text-[13px]" aria-live="polite">
                {t.ocrRemoveConfirm(name)}
              </p>
              <p class="m-0 text-[12px] text-text-muted">
                {t.ocrRemoveConfirmHint}
              </p>
              <div class="flex justify-end gap-[8px]">
                <button
                  bind:this={cancelButton}
                  type="button"
                  class="h-[30px] rounded-[6px] border border-border px-3 text-[13px] font-medium transition-colors duration-100 hover:bg-divider active:bg-border motion-reduce:transition-none"
                  onclick={() => cancelConfirm(true)}
                >
                  {t.ocrRemoveCancel}
                </button>
                <button
                  type="button"
                  class="h-[30px] rounded-[6px] bg-tomato px-3 text-[13px] font-bold whitespace-nowrap text-on-tomato transition-opacity duration-100 hover:opacity-90 active:opacity-80"
                  onclick={() => void removeLanguage(lang.tag)}
                >
                  {t.ocrRemoveConfirmButton}
                </button>
              </div>
            </div>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</Section>

<style>
  .ocr-indeterminate {
    animation: ocr-slide 1.1s ease-in-out infinite;
  }
  @keyframes ocr-slide {
    0% {
      transform: translateX(-100%);
    }
    100% {
      transform: translateX(260%);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .ocr-indeterminate {
      animation: none;
      width: 100%;
      opacity: 0.45;
    }
  }
</style>
