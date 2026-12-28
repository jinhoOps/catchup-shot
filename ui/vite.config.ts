import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import tailwindcss from "@tailwindcss/vite";

// Tauri가 1420 포트의 dev 서버를 기대합니다 (app/tauri.conf.json의 devUrl).
export default defineConfig({
  plugins: [tailwindcss(), svelte()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
  },
  build: {
    outDir: "dist",
    emptyOutDir: true,
    target: "chrome120",
    // 창마다 페이지 하나: 갤러리(index), 미니 팝업, 설정, 온보딩, 편집, 영역 캡처.
    rollupOptions: {
      input: {
        index: "index.html",
        popup: "popup.html",
        settings: "settings.html",
        onboarding: "onboarding.html",
        editor: "editor.html",
        capture: "capture.html",
      },
    },
  },
});
