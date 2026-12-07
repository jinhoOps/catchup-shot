<script>
  import { invoke } from "@tauri-apps/api/core";

  let version = $state("");

  invoke("app_version").then((v) => (version = v)).catch(() => {});

  function onKeydown(e) {
    if (e.key === "Escape") invoke("hide_gallery");
  }
</script>

<svelte:window onkeydown={onKeydown} />

<main>
  <header data-tauri-drag-region>
    <span class="logo">🍅</span>
    <strong>Catchup</strong>
    <span class="version">{version && `v${version}`}</span>
  </header>

  <section class="empty">
    <p>아직 스크린샷이 없습니다.</p>
    <p class="hint">Win+Shift+S로 캡처하면 여기에 나타납니다. (M1)</p>
  </section>
</main>

<style>
  main { display: flex; flex-direction: column; height: 100vh; }
  header {
    display: flex; align-items: center; gap: 8px;
    padding: 12px 16px; border-bottom: 1px solid var(--border);
  }
  .logo { font-size: 18px; }
  .version { margin-left: auto; color: var(--muted); font-size: 12px; }
  .empty {
    flex: 1; display: grid; place-content: center; text-align: center;
    color: var(--muted); padding: 24px;
  }
  .empty p { margin: 4px 0; }
  .hint { font-size: 12px; }
</style>
