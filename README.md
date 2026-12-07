# Catchup 🍅

Catch up on your screenshots — a lightweight Windows tray app.
Drag out, OCR search (ko/en/ja), lossless WebP, power-aware indexing.

Inspired by [ssut/Sukurini](https://github.com/ssut/Sukurini) (macOS). Written from scratch in Rust + Tauri.

> **Status:** M0 — 트레이, 싱글 인스턴스, 갤러리 창 수명주기 골격.

## 구조

```
crates/core   도메인 모델·설정 (OS 의존 없음)
app/          Tauri v2 앱 (= src-tauri): 트레이, 창 수명주기, 커맨드
ui/           Svelte 5 + Vite 갤러리 UI
```

## 개발

필요한 것: Rust 1.90+ (MSVC), Node 20+, WebView2 (Windows 11 기본 포함)

```bash
npm install
npm run tauri dev       # Vite dev 서버 + 앱 실행
npm run tauri build     # NSIS 인스톨러 (target/release/bundle/nsis)
cargo test --workspace
```

`rust-version`이 1.90이라 resolver가 Tauri 2.12.x에 머뭅니다. 2.13+를 쓰려면 Rust를 1.92 이상으로 올리고
`Cargo.toml`의 `rust-version`을 함께 올리세요.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.
