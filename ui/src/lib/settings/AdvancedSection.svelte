<script lang="ts">
  // 설정 창 맨 아래 "고급" 접힘 섹션: 눈에 띄지 않게 접어 두고 펼칠 때 OCR 언어 팩 상태를 불러옵니다.
  import Icon from "../components/Icon.svelte";
  import { ko } from "../i18n/ko";
  import type { OcrLanguage } from "../types";
  import { getOcrLanguages, installOcrLanguage } from "./api";
  import { errorText } from "./folders";

  const t = ko.settings;
  const INSTALLABLE = new Set(["ja", "zh-Hans", "zh-Hant"]);

  let expanded = $state(false);
  let loading = $state(false);
  let loadError = $state<string | null>(null);
  let languages = $state<OcrLanguage[] | null>(null);
  let installingTag = $state<string | null>(null);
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

  function toggle() {
    expanded = !expanded;
    if (expanded && languages === null && !loading) {
      void refresh();
    }
  }

  function shortReason(err: unknown): string {
    const raw = errorText(err, t.ocrLanguagesLoadFailed);
    return raw.length > 48 ? `${raw.slice(0, 47)}…` : raw;
  }

  async function addLanguage(tag: string) {
    if (installingTag !== null) return;
    installingTag = tag;
    const nextErrors = { ...installErrors };
    delete nextErrors[tag];
    installErrors = nextErrors;
    try {
      await installOcrLanguage(tag);
      const updated = await getOcrLanguages();
      languages = updated;
      // 설치 없이 돌아온 경우(UAC 취소)는 오류를 남기지 않고 조용히 대기 상태로 돌립니다.
    } catch (err) {
      installErrors = { ...installErrors, [tag]: shortReason(err) };
    } finally {
      installingTag = null;
    }
  }
</script>

<section aria-label={t.advancedTitle}>
  <button
    type="button"
    aria-expanded={expanded}
    aria-controls="advanced-panel"
    class="inline-flex items-center gap-[4px] rounded-[6px] px-[4px] py-[2px] text-[12px] font-medium text-text-muted transition-colors duration-100 hover:text-text"
    onclick={toggle}
  >
    <span class={["inline-flex transition-transform duration-150 motion-reduce:transition-none", expanded && "rotate-180"]}>
      <Icon name="chevron-down" size={14} />
    </span>
    {t.advancedTitle}
  </button>

  {#if expanded}
    <div id="advanced-panel" class="mt-[8px] rounded-[10px] border border-border bg-surface">
      <div class="px-[16px] pt-[14px] pb-[10px]">
        <p class="m-0 text-[14px]">{t.ocrLanguages}</p>
        <p class="m-0 mt-[2px] text-[12px] text-text-muted">{t.ocrLanguagesCaption}</p>
      </div>

      {#if loading && languages === null}
        <p class="m-0 px-[16px] pb-[14px] text-[12px] text-text-muted">{t.ocrLanguagesLoading}</p>
      {:else if loadError && languages === null}
        <div class="flex items-center justify-between gap-[12px] px-[16px] pb-[14px]">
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
            <li class="flex min-h-[38px] items-center justify-between gap-[12px] border-b border-divider px-[16px] py-[6px] text-[13px] last:border-b-0">
              <span>{t.ocrLangNames[lang.tag] ?? lang.tag}</span>
              {#if lang.installed}
                <span class="text-[12px] text-text-muted">{t.ocrInstalled}</span>
              {:else if installingTag === lang.tag}
                <span class="text-[12px] text-text-muted" aria-live="polite">{t.ocrInstalling}</span>
              {:else if INSTALLABLE.has(lang.tag)}
                <div class="flex items-center gap-[8px]">
                  {#if installErrors[lang.tag]}
                    <span class="max-w-[260px] truncate text-[12px] text-tomato-text" title={installErrors[lang.tag]}>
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
              {:else}
                <span class="text-[12px] text-text-muted">{t.ocrNotInstalled}</span>
              {/if}
            </li>
          {/each}
        </ul>
      {/if}
    </div>
  {/if}
</section>
