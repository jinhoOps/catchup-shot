# Catchup 🍅

Catch up on your screenshots — a lightweight Windows tray app.
Drag out, OCR search (ko/en/ja), lossless WebP, power-aware indexing.

Inspired by [ssut/Sukurini](https://github.com/ssut/Sukurini) (macOS). Written from scratch in Rust + Tauri.

> **Status:** M2 — 폴더 감시, 색인, 썸네일, 갤러리에 더해 드래그 아웃, PNG 복사, 탐색기에서 보기, 트레이 알림.

- 설계 규칙과 작업 방식: [`CLAUDE.md`](CLAUDE.md)
- UI/디자인 규칙: [`DESIGN.md`](DESIGN.md)

## 구조

```
crates/core      도메인 모델, IPC DTO, 설정 (OS 의존 없음)
crates/watcher   폴더 감시, 디바운스, 쓰기 완료 판정
crates/index     SQLite, 마이그레이션, FTS 검색
crates/imaging   이미지 정보, blake3 해시, WebP 썸네일
app/             Tauri v2 앱: 트레이, 창 수명주기, pipeline, IPC
ui/              Svelte 5 + TypeScript + Tailwind v4 갤러리
```

## 개발

필요한 것: Rust 1.90+ (MSVC), Node 20+, WebView2 (Windows 11 기본 포함)

```powershell
cd ui; npm install; cd ..
cargo install tauri-cli --version "~2.12" --locked

cargo tauri dev          # Vite dev 서버 + 앱
cargo tauri build        # NSIS 인스톨러
cargo test --workspace
cd ui; npm run check; npm run lint; cd ..
```

UI만 볼 때는 `cd ui; npm run dev` 후 브라우저에서 `http://localhost:1420/?n=1000`을 엽니다.
Tauri 밖에서는 개발 전용 목 데이터가 IPC를 대신합니다(`?n=0`이면 빈 갤러리).

`rust-version`이 1.90이라 resolver가 Tauri 2.12.x에 머뭅니다. 2.13+를 쓰려면 Rust를 1.92 이상으로 올리고
`Cargo.toml`의 `rust-version`을 함께 올리세요.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.
