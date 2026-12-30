# Catchup 🍅

소개 페이지: [jinhoops.github.io/catchup-shot](https://jinhoops.github.io/catchup-shot/)

새 스크린샷을 바로 붙여 넣고, 글자로 찾아 쓰는 Windows 트레이 앱.

![Catchup 갤러리와 미니 팝업](docs/images/hero.png)

## 설치

Windows 10 (22H2+) · Windows 11 (x64)

1. [Releases](https://github.com/jinhoOps/catchup-shot/releases)에서 `*-setup.exe`를 내려받아 실행합니다. 관리자 권한은 필요하지 않습니다.
2. 첫 실행 안내에서 감시 폴더, 시스템 트레이 아이콘 표시(기본 켜짐), WebP 옵션을 확인합니다. Catchup은 설정한 감시 폴더를 감시합니다.

> SmartScreen 경고가 뜨면 **추가 정보 → 실행**을 선택하세요. WebView2가 없으면 설치 중 자동으로 설치합니다.

## 사용법

- **찍고 바로 쓰기** — 감시 폴더에 새 스크린샷이 저장되면 미니 팝업을 띄웁니다. 기본은 작은 알림이며, 설정에서 미리보기 썸네일로 바꿀 수 있습니다. 카톡·슬랙 같은 앱으로 끌어 놓거나 PNG를 복사하고, 편집기를 열어 표시를 추가하세요.
- **클립보드 이미지 모으기** — 설정에서 켜면 복사한 이미지를 `사진\Screenshots\Catchup`에 PNG로 저장합니다. 기본값은 꺼짐이며, 캡처 도구가 이미 저장한 이미지와 중복되는 경우는 건너뜁니다.
- **갤러리와 OCR 검색** — 트레이 아이콘을 좌클릭하거나 `Alt + Shift + A`를 눌러 갤러리를 엽니다. 글자를 입력해 한국어·영어·일본어·중국어(간체·번체)로 찾을 수 있고, 빠진 Windows OCR 언어 팩은 설정에서 추가합니다.
- **날짜별 정리** — 감시 폴더마다 새 스크린샷을 날짜 폴더에 정리하고, 이미 있는 파일도 한 번에 옮길 수 있습니다. 기본 폴더 형식은 `yyyy-MM-dd`입니다.

![OCR 검색](docs/images/search.png)

카드를 우클릭하면 PNG·원본 복사, 폴더에서 보기, 갤러리에서 숨기기를 할 수 있습니다. 숨겨도 디스크의 파일은 그대로 둡니다.

| 키 | 동작 |
|---|---|
| `Alt + Shift + A` | 갤러리 열기/닫기 (전역 단축키, 변경 가능) |
| `Alt + Shift + S` | 영역 캡처 (전역 단축키, 변경 가능) |
| 글자 입력 | OCR 검색 |
| `↑` `↓` `←` `→` | 카드 이동 |
| `Enter` / `Ctrl + Enter` | PNG 복사 후 닫기 / 탐색기에서 보기 |
| `Ctrl + C` | 원본 이미지 복사 |
| `Space` / 더블 클릭 | 보기·편집 창 열기 |
| `Esc` | 검색어 지우기, 다시 누르면 닫기 |

편집기에서 펜·형광펜·지우개·화살표·사각형·숫자 스탬프·모자이크·자르기·중간 잘라내기를 사용할 수 있습니다. 도구를 고르지 않은 채로, 또는 **객체 선택**으로 이미 그린 것을 다시 골라 옮기거나 고치고 지울 수 있습니다. 빈 곳에서 끌면 여러 개를 한꺼번에 고릅니다. OCR 글자를 드래그해 복사할 수도 있습니다. **저장**은 원본을 덮어쓰지 않고 `사진\Screenshots\Catchup`에 새 PNG를 만듭니다.

![영수증 번호에 사각형과 화살표를 그린 간단 편집기](docs/images/editor.png)

**영역 캡처**는 단축키를 누른 순간의 화면(마우스가 있는 모니터)을 멈추고, 끌어서 고른 영역에 편집기 도구로 바로 그리게 해 줍니다. `Enter`나 **캡처**는 클립보드에 복사하고, `Ctrl + S`는 `사진\Screenshots`에 PNG로 저장합니다. `Esc`는 취소입니다.

- **설정** — 트레이 아이콘 우클릭 → `설정…`에서 네 탭을 엽니다.
  - **일반**: Windows 시스템(로그인 시 실행·새로 설치하면 켜짐, 항상 시스템 트레이에 표시·기본 켜짐), 갤러리·최근 스크린샷 붙여넣기·영역 캡처 전역 단축키, 미니 팝업 모양, 업데이트 확인
  - **폴더**: 감시 폴더, 날짜 폴더 정리 형식과 기존 파일 정리
  - **이미지**: 클립보드 저장(기본 꺼짐), 선택형 무손실 WebP 변환(기본 꺼짐)과 기존 PNG 일괄 변환
  - **검색**: OCR 색인 현황, 배터리 절약, 다섯 언어 팩 설치

![이미지 설정: WebP 변환과 클립보드 저장](docs/images/settings.png)

> OCR과 이미지 편집은 PC 안에서 처리합니다. WebP는 전원 연결 시 픽셀 검증을 거쳐 변환하며, 원본 PNG는 기본적으로 휴지통으로 보냅니다. 설정에서 바로 삭제를 선택할 수도 있습니다.

---

## 개발

- 설계·IPC 계약: [`CLAUDE.md`](CLAUDE.md) · UI 규칙: [`DESIGN.md`](DESIGN.md)
- 요구 환경: Rust 1.90+ (MSVC), Node.js 22+, WebView2 (Windows 11 기본 포함)

```text
crates/core          도메인 모델, IPC DTO, 설정, 전원 정책
crates/watcher       폴더 감시와 파일 쓰기 완료 판정
crates/index         SQLite 색인, FTS5 검색
crates/imaging       썸네일과 무손실 WebP 변환·검증
crates/ocr           OCR 인터페이스와 Windows 구현
crates/platform-win  Windows 전원, 단축키, 클립보드, 파일 작업
app/                 Tauri 앱, 트레이, 창, 스케줄러, 업데이터
ui/                  Svelte 5 + TypeScript + Tailwind CSS v4
```

```powershell
# 최초 1회
cd ui; npm install; cd ..
cargo install tauri-cli --version "~2.12" --locked

# 개발 / 빌드
cargo tauri dev
cargo tauri build

# 검사
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd ui; npm run check; npm run lint; cd ..
```

README 이미지(`docs/images/*.png`)는 목 데이터 UI에서 자동으로 찍습니다. UI를 바꾼 뒤 `cd ui; npm run shots`(일부만: `npm run shots -- editor`)를 실행하면 갤러리·검색·편집기·설정 이미지를 다시 만듭니다. 설치된 Edge를 headless로 쓰며, 장면은 `ui/src/lib/dev/showcase.ts`, 찍는 순서와 동작은 `tools/readme-shots.mjs`에 있습니다.

UI 미리보기는 `cd ui; npm run dev` 후 `http://localhost:1420/?n=1000`에서 확인합니다. `/popup.html?mode=compact`, `/popup.html?mode=thumbnail`, `/editor.html?id=1`, `/settings.html?tab=general|folders|image|search`, `/onboarding.html`도 열 수 있습니다. Tauri 밖에서는 목 데이터가 IPC를 대신합니다 (`?n=0`은 빈 갤러리).

`rust-version`이 `1.90`이라 Tauri `2.12.x`를 사용합니다. Tauri `2.13+`로 올리려면 Rust와 `Cargo.toml`의 `rust-version`도 함께 올려야 합니다.

## License

Inspired by [ssut/Sukurini](https://github.com/ssut/Sukurini) (macOS). Written from scratch in Rust + Tauri.

Licensed under [Apache-2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT).
