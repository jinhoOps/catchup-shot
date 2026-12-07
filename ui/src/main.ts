import { mount } from "svelte";
import "pretendard/dist/web/variable/pretendardvariable-dynamic-subset.css";
import "@fontsource/fredoka/600.css";
import "./app.css";
import App from "./App.svelte";

if (import.meta.env.DEV && !("__TAURI_INTERNALS__" in window)) {
  const { installMock } = await import("./lib/dev/mock");
  installMock(new URLSearchParams(location.search));
}

export default mount(App, { target: document.getElementById("app")! });
