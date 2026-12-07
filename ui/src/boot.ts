// 세 창(갤러리, 미니 팝업, 설정)이 같이 쓰는 시작 코드: 글꼴, 스타일, 개발용 IPC 목.
import { mount, type Component } from "svelte";
import "pretendard/dist/web/variable/pretendardvariable-dynamic-subset.css";
import "@fontsource/fredoka/600.css";
import "./app.css";

export async function boot(App: Component) {
  if (import.meta.env.DEV && !("__TAURI_INTERNALS__" in window)) {
    const { installMock } = await import("./lib/dev/mock");
    installMock(new URLSearchParams(location.search));
  }
  return mount(App, { target: document.getElementById("app")! });
}
