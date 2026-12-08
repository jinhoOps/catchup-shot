<script lang="ts">
  // 설정 창 검색 탭 "OCR 언어" 섹션: 탭을 처음 열 때만 설치된 언어 팩을 조회하고 설치 진행률을 보여 줍니다.
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { ko } from "../i18n/ko";
  import { EVENTS, type OcrInstallProgress, type OcrLanguage } from "../types";
  import { getOcrLanguages, installOcrLanguage } from "./api";
  import { errorText } from "./folders";
  import Section from "./Section.svelte";

  let { active }: { active: boolean } = $props();

  const t = ko.settings;

  let loading = $state(false);
  let loadError = $state<string | null>(null);
  let languages = $state<OcrLanguage[] | null>(null);
  let installingTag = $state<string | null>(null);
  let installingPercent = $state<number | null>(null);
  let installErrors = $state<Record<string, string>>({});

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

  async function addLanguage(tag: string) {
    if (installingTag !== null) return;
    installingTag = tag;
    installingPercent = null;
    const nextErrors = { ...installErrors };
    delete nextErrors[tag];
    installErrors = nextErrors;
    try {
      await installOcrLanguage(tag);
      languages = await getOcrLanguages();
      // 설치 없이 돌아온 경우(UAC 취소)는 오류를 남기지 않고 대기 상태로 돌립니다.
    } catch (err) {
      installErrors = { ...installErrors, [tag]: shortReason(err) };
    } finally {
      installingTag = null;
      installingPercent = null;
    }
  }

  onMount(() => {
    const unlisten = listen<OcrInstallProgress>(EVENTS.ocrInstallProgress, (e) => {
      if (e.payload.tag === installingTag) {
        installingPercent = e.payload.percent;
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
        <li class="flex min-h-[42px] items-center justify-between gap-[12px] border-b border-divider px-[16px] py-[8px] text-[13px] last:border-b-0">
          <span>{t.ocrLangNames[lang.tag] ?? lang.tag}</span>
          {#if lang.installed}
            <span class="text-[12px] text-text-muted">{t.ocrInstalled}</span>
          {:else if installingTag === lang.tag}
            <div
              class="flex min-w-[132px] flex-col items-end gap-[5px]"
              role="progressbar"
              aria-label={t.ocrLangNames[lang.tag] ?? lang.tag}
              aria-valuemin={0}
              aria-valuemax={100}
              aria-valuenow={installingPercent ?? undefined}
            >
              <span class="text-[12px] text-text-muted tabular-nums" aria-live="polite">
                {installingPercent !== null ? t.ocrInstallingPercent(installingPercent) : t.ocrInstalling}
              </span>
              <div class="h-[4px] w-[120px] overflow-hidden rounded-full bg-divider">
                {#if installingPercent !== null}
                  <div
                    class="h-full rounded-full bg-tomato transition-[width] duration-150 motion-reduce:transition-none"
                    style="width: {installingPercent}%"
                  ></div>
                {:else}
                  <div class="ocr-indeterminate h-full w-[42%] rounded-full bg-tomato"></div>
                {/if}
              </div>
            </div>
          {:else}
            <div class="flex items-center gap-[8px]">
              {#if installErrors[lang.tag]}
                <span class="max-w-[240px] truncate text-[12px] text-tomato-text" title={installErrors[lang.tag]}>
                  {t.ocrInstallFailed(installErrors[lang.tag])}
                </span>
              {/if}
              <button
                type="button"
                disabled={installingTag !== null}
                class="rounded-[6px] px-[6px] py-[2px] text-[12px] font-medium text-tomato-text hover:bg-tomato-soft disabled:cursor-default disabled:opacity-40"
                onclick={() => void addLanguage(lang.tag)}
              >
                {t.ocrAdd}
              </button>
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
