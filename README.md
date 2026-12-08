# Catchup 🍅

새 스크린샷을 바로 끌어다 쓰고, 글자로 찾는 Windows 트레이 앱.

![Catchup 갤러리와 미니 팝업](docs/images/hero.png)

## 설치

Windows 10 (22H2+) · Windows 11 (x64)

1. [Releases](https://github.com/jinhoOps/catchup-shot/releases)에서 `*-setup.exe` 내려받아 실행 (관리자 권한 불필요)
2. 트레이 아이콘이 뜨면 끝 — 평소처럼 `Win + Shift + S`로 찍어 보세요

> SmartScreen 경고가 뜨면 **추가 정보 → 실행**. WebView2가 없으면 설치 중 자동 설치됩니다.

## 사용법

- **바로 쓰기** — 새 스크린샷이 저장되면 미니 팝업이 뜹니다. 썸네일을 카톡 · 슬랙으로 **드래그**하거나 클릭해 PNG 복사.
- **찾아 쓰기** — 트레이 아이콘 **좌클릭**으로 갤러리를 열고, 글자를 바로 입력해 OCR 검색(한·영·일, 오프라인). 카드를 더블 클릭하면 편집 창에서 자르기·표시·모자이크와 OCR 글자 선택을 할 수 있습니다.
- **카드 메뉴** — 우클릭으로 PNG 또는 원본 복사, 탐색기에서 보기, 갤러리에서 숨기기를 실행합니다. 숨겨도 파일은 삭제되지 않습니다.

![OCR 검색 (다크 모드)](docs/images/search.png)

| 키 | 동작 |
|---|---|
| 글자 입력 | 바로 검색 |
| `↑` `↓` `←` `→` | 카드 이동 (`↓`로 목록 진입, 맨 윗줄 `↑`로 검색창 복귀) |
| `Enter` | PNG 복사 후 닫기 |
| `Ctrl + Enter` | 탐색기에서 열기 |
| `Space` / 더블 클릭 | 편집 창 열기 |
| `Esc` | 검색어 지우기 → 닫기 |

편집 창에서는 OCR 글자를 드래그해 선택하고 복사할 수 있습니다. 우측 하단의 해상도·배율을 누르면 100% 원본 크기와 창 맞춤을 전환합니다.

- **설정** — 트레이 **우클릭 → `설정…`** 에서 감시 폴더, 로그인 시 실행, 선택적 무손실 WebP 절약(원본은 휴지통으로 이동), 배터리 절약, 업데이트를 바꿉니다.

<img src="docs/images/settings.png" alt="Catchup 설정" width="460" />

> 모든 처리(OCR · WebP)는 내 PC 안에서만 동작하며, 원본 파일을 영구 삭제하지 않습니다.

---

## 개발

- 설계 규칙 · IPC 계약: [`CLAUDE.md`](CLAUDE.md) · UI/디자인 규칙: [`DESIGN.md`](DESIGN.md)
- 요구 환경: Rust 1.90+ (MSVC), Node.js 22+, WebView2 (Windows 11 기본 포함)

```text
crates/core          도메인 모델, IPC DTO, 설정, 전원 정책 (OS 의존 없음)
crates/watcher       폴더 감시, 디바운스, 쓰기 완료 판정
crates/index         SQLite, 마이그레이션, FTS5 검색
crates/imaging       이미지 정보, blake3 해시, WebP 썸네일·무손실 변환·픽셀 검증
crates/ocr           OcrEngine 트레이트, Windows.Media.Ocr 구현
crates/platform-win  전원, EcoQoS, 드래그, 클립보드, 자동 실행, 다이얼로그, 전역 단축키
app/                 Tauri v2 앱 (트레이, 창 수명주기, 파이프라인, 스케줄러, 업데이터, IPC)
ui/                  Svelte 5 + TypeScript + Tailwind CSS v4 (갤러리, 미니 팝업, 설정)
```

```powershell
# 최초 1회
cd ui; npm install; cd ..
cargo install tauri-cli --version "~2.12" --locked

# 실행 / 빌드
cargo tauri dev          # Vite dev 서버 + 앱
cargo tauri build        # NSIS 인스톨러

# 검사 / 테스트
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd ui; npm run check; npm run lint; cd ..
```

- **UI 단독 미리보기**: `cd ui; npm run dev` 후 `http://localhost:1420/?n=1000` (`?n=0` 빈 갤러리), `/popup.html`, `/settings.html` (Tauri 밖에서는 목 데이터가 IPC를 대신합니다).
- **MSRV 참고**: `rust-version`이 `1.90`이라 Tauri `2.12.x`에 머뭅니다. `2.13+`는 Rust `1.92+`와 `Cargo.toml`의 `rust-version` 상향이 필요합니다.

## License

Inspired by [ssut/Sukurini](https://github.com/ssut/Sukurini) (macOS). Written from scratch in Rust + Tauri.

Licensed under [Apache-2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT).
