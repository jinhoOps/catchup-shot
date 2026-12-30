# CLAUDE.md — Catchup

Windows 트레이 상주형 스크린샷 도우미. 새 스크린샷을 알리고, 탐색기를 열지 않고 바로 끌어다 쓰고, OCR로 검색합니다.
macOS 앱 [ssut/Sukurini](https://github.com/ssut/Sukurini)의 콘셉트만 참고했고 코드는 전부 새로 작성합니다.

- 설계 문서(기준): https://claude.ai/artifact/AYPfnrmfXCwUTMsLNG3SQJ
- UI/디자인 규칙: [`DESIGN.md`](./DESIGN.md)
- 이 파일과 설계 문서가 충돌하면 설계 문서를 따르고, 이 파일을 고치자고 제안합니다.

---

## 1. 스택

| 영역 | 선택 |
|---|---|
| 언어 | Rust (edition 2024, stable) |
| 앱 셸 | Tauri v2 |
| 프론트엔드 | Svelte 5 (runes) + Vite + TypeScript + Tailwind CSS v4 |
| DB | SQLite (`rusqlite`, `bundled`) + FTS5 `trigram` |
| 대상 OS | Windows 10 22H2+ / Windows 11, x86_64. WebView2 필수 |

macOS·Linux 지원은 비목표입니다. 다만 `core`, `index`, `imaging`은 OS 의존성 없이 작성해서 리눅스 CI에서도 테스트가 돌아야 합니다.

## 2. 레포 구조

```
catchup-shot/
├─ Cargo.toml            # [workspace]
├─ crates/
│  ├─ core/              # 도메인 모델, 이벤트, 설정, 전원 정책 판정 (순수 Rust)
│  ├─ watcher/           # notify 기반 폴더 감시, 디바운스, 쓰기 완료 판정
│  ├─ index/             # SQLite 스키마, 마이그레이션, 쿼리, FTS 검색
│  ├─ imaging/           # 썸네일, 무손실 WebP, 픽셀 검증
│  ├─ ocr/               # trait OcrEngine + Windows.Media.Ocr 구현 (cfg(windows))
│  └─ platform-win/      # 전원, EcoQoS, 클립보드 리스너, Known Folder, 휴지통
├─ app/                  # src-tauri: 트레이, 창 수명주기, IPC, pipeline, scheduler
├─ site/                 # GitHub Pages 제품 소개 페이지
└─ ui/                   # Svelte 프론트엔드
```

### 의존 방향 (어기면 안 됨)

```
app ──► watcher, index, imaging, ocr, platform-win ──► core
ui  ──(IPC only)──► app
```

- `core`는 다른 내부 크레이트에 의존하지 않습니다. `tauri`, `windows` 크레이트도 쓰지 않습니다.
- `tauri` 의존성은 `app`에만 둡니다. 라이브러리 크레이트는 Tauri를 모릅니다.
- `windows` 크레이트는 `ocr`, `platform-win`에서만, 그리고 `#[cfg(windows)]` 뒤에서만 씁니다. 비 Windows에서는 no-op 또는 `Unsupported` 에러를 내는 스텁을 둡니다.
- UI는 파일 시스템에 직접 접근하지 않습니다. 모든 데이터는 IPC 커맨드와 이벤트로만 오갑니다.

## 3. 명령어

```powershell
# 최초 1회
cd ui; npm install; cd ..
# rust-version이 1.90이라 Tauri는 2.12.x에 머뭅니다. Rust 1.92+로 올리면 "^2"로 바꿔도 됩니다.
cargo install tauri-cli --version "~2.12" --locked

# 개발 실행 (Vite dev server + 앱)
cargo tauri dev

# 테스트 / 린트 (커밋 전 반드시 통과)
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd ui; npm run check; npm run lint; cd ..

# 릴리스 빌드 (NSIS 인스톨러)
cargo tauri build
```

릴리스: `[workspace.package] version`을 올리고 `v{version}` 태그를 푸시하면 `.github/workflows/release.yml`이
서명된 NSIS 설치 프로그램, `.sig`, `latest.json`을 **초안** 릴리스에 올립니다. 빌드 캐시는 같은 워크플로가
main에서 컴파일만 해서 데워 두고(의존성 변경 시·주 2회), 태그 실행은 그 캐시를 복원만 합니다. 초안을 Publish해야 업데이터가
`releases/latest/download/latest.json`에서 새 버전을 봅니다. 서명 키는 GitHub Secrets
`TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`에만 있고, 레포에는 공개 키만 둡니다.
업데이트 확인은 앱을 실행할 때마다 한 번(`autoUpdateCheck`)이고, 새 버전이 있으면 릴리스 빌드는 내려받고 서명 확인까지만 해 두고, 트레이 "종료"를 누를 때나 사용자가 자리를 비웠을 때(보이는 창·일괄 작업 없음, 입력 10분 없음)에 설치합니다. `autoUpdateCheck`가 꺼져 있으면 이 두 경우에도 설치하지 않고, 사용자가 직접 눌러야만 설치합니다. 트레이 "업데이트 확인"은 새 버전이 있으면 받아만 두고 업데이트 팝업을 띄웁니다(디버그 빌드는 받지 않고 팝업만). 설치하면 앱이 다시 시작되므로 트레이에서는 바로 설치하지 않고, 트레이 "업데이트 설치 (v…)"도 같은 팝업을 띄웁니다. 팝업의 "업데이트"와 설정의 설치 버튼은 바로 설치하되, 편집 창·영역 캡처 창이 열려 있거나 일괄 작업 중이면 설치하지 않고 이유를 알립니다.

작업을 끝냈다고 보고하기 전에 위 테스트·린트 명령을 직접 실행하고 결과를 확인합니다. 실행하지 못했다면 못 했다고 말합니다.

## 4. 핵심 동작 규칙

### 4-1. 파일 안전 (최우선)
- **사용자 원본 파일은 절대 삭제하지 않습니다.** 원본을 치워야 할 때는 `trash` 크레이트로 휴지통에 보냅니다.
- WebP 변환은 이 순서를 그대로 지킵니다: 디코딩 → `.tmp`에 인코딩 → 재디코딩 후 RGBA 바이트 비교 → fsync → 원자적 rename → 원본 휴지통 → DB 갱신. 비교가 하나라도 다르면 중단하고 `.tmp`만 지웁니다.
- 이 경로에는 반드시 테스트를 둡니다: 검증 실패 시 원본이 그대로 남는지, 중간에 실패해도 원본과 DB가 일관적인지 확인합니다.
- 변환은 `webp_conversions` 저널에 단계를 남기고, 앱 시작 시 끝나지 않은 기록을 복구합니다. 앱이 지울 수 있는 파일은 저널로 우리 것임을 확인한 `.webp`, `.tmp`, 앱 데이터 폴더(썸네일, `drag\` PNG 사본)뿐입니다.

### 개발용 환경 변수 (디버그 빌드 전용)
| 변수 | 용도 |
|---|---|
| `CATCHUP_FORCE_POWER=ac\|battery\|low\|saver` | 전원 상태를 흉내 냄 |
| `CATCHUP_REQUEUE_OCR=1` | 시작할 때 모든 행의 OCR을 다시 대기로 |
| `CATCHUP_DATA_DIR=<폴더>` | DB·썸네일을 격리된 폴더에 둠(실데이터를 건드리지 않는 시험용) |
| `CATCHUP_WEBP_MIN_AGE_SECS=<초>` | WebP 변환 대상의 "1시간 지남" 규칙을 줄임 |
| `CATCHUP_ORGANIZE_MIN_AGE_SECS=<초>` | 날짜 폴더 정리(지연 이동)의 "1시간 지남" 규칙을 줄임 |
| `CATCHUP_DRAG_SAMPLE=<파일>` | 드래그용 PNG 사본 생성 시간 측정 테스트 입력 |

### 4-2. 성능 예산
| 항목 | 목표 |
|---|---|
| 대기 시 메모리 (갤러리 창 없음) | 30 MB 미만 |
| 대기 시 CPU | 0% 근처. 폴링 루프 금지, 이벤트 기반으로 작성 |
| 새 스크린샷 → 트레이 알림 | 1초 이내 |
| 갤러리 열기 (창 생성 포함) | 400ms 이내 |
| 썸네일 | 긴 변 320px WebP, `%LOCALAPPDATA%\Catchup\thumbs\{id}.webp` |

- 갤러리 창은 처음부터 만들지 않습니다. 열 때 생성하고, hide 후 5분이 지나면 destroy해서 WebView2를 해제합니다.
- 무거운 작업(OCR, 인코딩)은 `spawn_blocking` 또는 전용 워커 스레드에서 돌리고, 워커 스레드에는 EcoQoS를 겁니다.

### 4-3. 전원 정책
`core::PowerPolicy`가 판정하고 `app::scheduler`가 따릅니다.

| 정책 | 조건 | OCR 워커 | WebP |
|---|---|---|---|
| Normal | AC 전원 | 2 | 허용 |
| Throttle | 배터리 | 1, 작업 간 1초 | 중지 |
| Paused | 절전 모드 또는 배터리 20% 미만 | 0 | 중지 |

등록과 썸네일 생성은 정책과 관계없이 항상 처리합니다.

### 4-4. DB
- 스키마 변경은 `index/migrations/NNNN_설명.sql`로만 하고, `rusqlite_migration`으로 적용합니다. 이미 배포된 마이그레이션은 수정하지 않습니다.
- 한글 검색: 3글자 이상은 FTS5 trigram, 2글자 이하는 `LIKE`로 처리하고 결과를 병합합니다.
- 띄어 쓴 단어는 이어진 문구 결과 뒤에 단어마다 따로(AND, 최대 6개) 찾고, 3글자 이상인 단어는 파일 이름과 만든 날짜(현지 `YYYY-MM-DD HH:MM`)에서도 찾습니다.
- 정확한 결과가 `limit`보다 적고 한글이 3음절 이상이면 `core::fuzzy`의 자모 근사 검색(비슷한 자모는 반만 셈, 띄어쓰기 무시)으로 OCR 오독을 찾아 뒤에 붙입니다. 모든 OCR 텍스트를 훑으므로, 질의 음절이 충분히 들어 있는 행만 자모 비교를 합니다.
- 경로는 DB에 절대 경로로 저장합니다. 비교할 때는 대소문자를 무시합니다(Windows).

## 5. IPC 계약

커맨드 이름과 이벤트 이름은 아래에 고정합니다. 바꾸려면 이 표부터 고칩니다.

| Command | 반환 |
|---|---|
| `list_shots(cursor: Option<i64>, limit: u32)` | `Page<ShotDto>` |
| `search(query: String, limit: u32)` | `Vec<ShotDto>` |
| `start_drag(id: i64)` | `()` |
| `start_drag_many(ids: Vec<i64>)` | `()` (여러 장을 한 번에 끌기, 최대 200장, 폴더가 달라도 됨) |
| `copy_shot_files(ids: Vec<i64>)` | `()` (여러 장을 파일(`CF_HDROP`)로 복사. WebP는 끌 때와 같은 PNG 사본이고, WebP 자동 변환을 켠 상태의 PNG는 변환이 원본을 휴지통으로 보내도 붙여넣을 수 있게 `drag\clip` 사본을 올림) |
| `copy_png(id: i64)` | `()` |
| `copy_original(id: i64)` | `()` (원본 파일 형식 그대로 클립보드 복사. WebP 자동 변환을 켠 상태의 PNG는 `drag\clip` 사본) |
| `copy_text(text: String)` | `()` (유니코드 텍스트 클립보드 복사) |
| `copy_shot_text(id: i64)` | `()` (편집 창과 같이 다시 읽어 글자 전체를 텍스트로 복사. 언어 엔진이 같은 자리를 겹쳐 읽은 줄은 하나만 남김) |
| `reveal(id: i64)` | `()` |
| `trash_shots(ids: Vec<i64>)` | `()` (원본을 휴지통으로 보내고 목록에서 뺌, 최대 200장. WebP 변환 중이거나 휴지통이 거절한 장은 남기고 장 수를 에러로 알림) |
| `hide_gallery()` | `()` |
| `open_settings()` | `()` (비동기 창 생성) |
| `open_editor(id: i64)` | `()` (간단 편집 창 열기/전환) |
| `recognize_shot_text(id: i64)` | `Vec<OcrLineDto>` (편집 창의 OCR 텍스트 선택용 단어 좌표) |
| `get_shot(id: i64)` | `ShotDto` |
| `get_shot_image(id: i64)` | `Response` (원본 이미지 바이트) |
| `save_edited_image(raw PNG bytes)` | `String` (연결된 기본 스크린샷 폴더 아래 `Catchup`에 새 PNG 저장) |
| `save_edited_image_as(raw PNG bytes)` | `Option<String>` (다른 이름으로 저장 대화 상자에서 고른 경로에 PNG 저장, 취소 시 `None`) |
| `copy_edited_image(raw PNG bytes)` | `()` (파일 저장 없이 클립보드 복사) |
| `get_capture_frame()` | `Response` (영역 캡처 창이 덮을 얼린 화면. 너비·높이 u32 LE 8바이트 + RGBA, 한 번만 가져갈 수 있음) |
| `show_capture()` | `()` (얼린 화면을 다 그린 영역 캡처 창을 보이고 포커스를 줌) |
| `save_capture(raw PNG bytes)` | `String` (Windows 기본 스크린샷 폴더 `사진\Screenshots`에 `Screenshot 날짜 시각.png`로 저장. 클립보드 복사는 `copy_edited_image`) |
| `reveal_edited(name: String)` | `()` (`save_edited_image`가 저장한 `Catchup` 폴더 바로 아래 파일을 탐색기에서 선택) |
| `reveal_edited_path(path: String)` | `()` (`save_edited_image_as`로 저장한 파일을 탐색기에서 선택, 세션 허용 목록만 허용) |
| `get_settings()` / `set_settings(settings: Settings)` | `Settings` |
| `pick_folder()` | `Option<String>` |
| `get_watch_folders()` | `Vec<WatchFolderDto>` |
| `get_launch_at_login()` / `set_launch_at_login(on: bool)` | `bool` / `()` |
| `get_webp_stats()` | `WebpStatsDto { converted, savedBytes, pending }` |
| `get_ocr_stats()` | `OcrStatsDto { total, done, pending }` |
| `get_index_progress()` | `Option<IndexProgress { done, total }>` (진행 중인 OCR 회차의 마지막 진행률, 읽는 중이 아니면 `None`. 새로 만든 갤러리 창이 처음 그릴 때 씀) |
| `get_app_version()` | `String` |
| `check_update()` | `Option<UpdateInfoDto { version, notes }>` (네트워크 확인) |
| `get_pending_update()` | `Option<UpdateInfoDto>` (네트워크 없이, 이미 찾은 업데이트) |
| `install_update()` | `()` (내려받기·서명 확인 후 NSIS를 passive로 실행, 앱 종료. 편집 창이 열려 있거나 일괄 작업 중이면 이유를 에러로 알림) |
| `open_url(url: String)` | `()` (`https://github.com/jinhoOps/catchup-shot`만 허용) |
| `get_ocr_languages()` | `Vec<OcrLanguageDto { tag, installed, primary }>` |
| `install_ocr_language(tag: String)` | `()` (`ko`, `en`, `ja`, `zh-Hans`, `zh-Hant`. UAC 한 번 + `ocr-install:progress` 이벤트, 취소하면 조용히 `Ok`. 성공하면 OCR 다시 읽기) |
| `remove_ocr_language(tag: String)` | `()` (설치된 OCR 언어 팩 삭제. Windows 표시 언어(주 언어)와 마지막 남은 언어는 거부. UAC 한 번 + `ocr-install:progress` 이벤트, 취소하면 조용히 `Ok`. 성공하면 엔진을 다시 불러와 OCR 다시 읽기) |
| `get_system_checks()` | `SystemCheckDto { printScreenSnipping, notifications }` (각 값 `"on"\|"off"\|"unknown"`, 읽기 전용 Windows 설정 점검. 못 읽으면 `unknown`) |
| `open_system_settings(page: String)` | `()` (허용 목록의 `ms-settings:easeofaccess-keyboard`, `ms-settings:notifications`만 열고 그 외는 거부) |
| `get_hotkey_errors()` | `HotkeyErrorsDto { gallery, pasteLatest, capture }` (단축키별 등록 실패 문구) |
| `set_hotkey_suspended(suspended: bool)` | `()` (설정 창에서 단축키를 녹화하는 동안 잠시 해제) |
| `get_organize_stats()` | `OrganizeStatsDto { unorganized }` (정리되지 않고 폴더 맨 위에 남은 장 수) |
| `organize_existing_shots()` | `OrganizeResultDto { moved, failed }` (기존 스크린샷을 날짜 폴더로 정리) |
| `convert_existing_webp()` | `WebpBatchResultDto { converted, skipped, failed, savedBytes }` (기존 PNG 일괄 WebP 변환) |

| Event | Payload |
|---|---|
| `shot:new` | `ShotDto` |
| `shot:updated` | `ShotDto` |
| `shot:removed` | `{ id: i64 }` |
| `update:available` | `UpdateInfoDto` |
| `ocr-install:progress` | `OcrInstallProgress { tag: String, percent: Option<u8> }` (OCR 언어 팩 설치·삭제 진행률) |
| `webp-batch:progress` | `WebpBatchProgress { done: u32, total: u32 }` |
| `editor:open` | `EditorOpenPayload { id: i64 }` |
| `index:progress` | `{ done: u32, total: u32 }` (OCR 진행률, 트레이·검색 결과 줄의 "글자 읽는 중") |

- `ShotDto.contentRev`는 파일 해시에서 만든 값으로, 같은 경로의 썸네일을 덮어쓴 뒤 UI가 썸네일 URL 쿼리(`?v=`)에 붙여 WebView 캐시를 피합니다(asset 프로토콜은 쿼리를 무시하고 경로만 봅니다).
- DTO는 `core`에 정의하고 `serde(rename_all = "camelCase")`를 붙입니다. TS 타입은 `ui/src/lib/types.ts`에 같은 모양으로 유지합니다.
- asset 프로토콜 scope는 썸네일 폴더 하나로만 제한합니다.

## 6. 코딩 규칙

### Rust
- 에러: 라이브러리 크레이트는 `thiserror`, `app`은 `anyhow`. IPC 경계에서는 사람이 읽을 수 있는 문자열 에러로 변환합니다.
- 테스트 코드 밖에서 `unwrap()` / `expect()`를 쓰지 않습니다. 정말 불변식이면 `expect("이유")`로 이유를 적습니다.
- 로그는 `tracing`. 파일 경로는 `debug` 이하에서만 남깁니다. OCR 텍스트는 로그에 남기지 않습니다(개인정보).
- `unsafe`는 `platform-win`과 `ocr`의 FFI 경계에서만 쓰고, 블록마다 `// SAFETY:` 주석을 답니다.
- 공개 API에는 `///` 문서 주석을 씁니다. 주석과 문서는 한국어로 써도 됩니다.

### 프론트엔드
- Svelte 5 runes(`$state`, `$derived`, `$effect`)만 씁니다. 레거시 store 문법은 쓰지 않습니다.
- 스타일은 Tailwind 유틸리티와 `DESIGN.md`의 디자인 토큰(CSS 변수)만 씁니다. 하드코딩 색상은 금지합니다.
- UI 문자열은 한국어가 기본이며 `ui/src/lib/i18n/ko.ts`에 모읍니다.

### 커밋
- Conventional Commits: `feat(watcher): ...`, `fix(index): ...`, `chore: ...`
- scope는 크레이트 이름 또는 `ui`, `app`, `ci`, `docs`.
- 한 커밋에는 한 가지 일만 담습니다.

## 7. 마일스톤

| 단계 | 범위 | 완료 기준 |
|---|---|---|
| **M0** | workspace, Tauri 골격, 트레이, 싱글 인스턴스, 갤러리 창 지연 생성·파괴 | 트레이 아이콘이 뜨고 좌클릭으로 빈 갤러리가 열리고 닫힘. 종료 메뉴 동작 |
| M1 | watcher, index, 썸네일, 갤러리 UI | Win+PrtSc 후 1초 안에 갤러리에 표시 |
| M2 | 드래그 아웃, PNG 복사, 탐색기에서 열기, 트레이 깜빡임, 미니 팝업, 설정 창(이미 있는 기능만) | 카톡과 슬랙에 드래그로 전송 성공 |
| M3 | OCR, 검색 | 한·영·일 텍스트 검색 동작 |
| M4 | 전원 정책 Scheduler | 배터리 사용 시 CPU 사용량 감소 확인 |
| M5 | WebP 옵트인 변환 | 검증 실패 시 원본 보존 테스트 통과 |
| M6 | 클립보드 캡처, 전역 단축키, 설정 UI 완성, 첫 실행 온보딩(설정 가이드, 끝에 GitHub ⭐), 인스톨러, 업데이터 | 다른 PC에 설치해서 사용 가능 |

**현재 단계: M6** 구현 완료, 실사용 확인 중. 전역 단축키(Win32 RegisterHotKey), 영역 캡처(`Alt+Shift+S`, 화면을 얼려 고른 영역을 편집 창 도구로 그리고 클립보드에 복사하거나 `사진\Screenshots`에 저장), 클립보드 이미지 저장(기본 꺼짐, `사진\Screenshots\Catchup`, Win+Shift+S 중복은 픽셀 비교로 거름), 첫 실행 안내(클립보드·WebP 선택, 끝에 GitHub ⭐), 설정 "고급"의 OCR 언어 팩 추가(일·중), 업데이터와 NSIS 설치 프로그램, 태그 릴리스 워크플로가 들어갔습니다. 남은 확인: 실제 단축키 누르기, 브라우저 복사·Win+Shift+S 저장, UAC 언어 팩 설치, 첫 릴리스 태그와 다른 PC 설치·업데이트. M5는 WebP 옵트인 변환 완료(libwebp 무손실, 실제 스크린샷 약 60% 절약, 검증 실패·크래시 복구 테스트 통과, WebP는 끌어낼 때 PNG 사본으로 넘김). M4는 전원 정책 Scheduler 완료(같은 OCR 작업에서 배터리 시 CPU 약 8.6배 감소 측정). M3는 한·영 검색 확인으로 마무리했고, 일본어 검색은 일본어 OCR 언어팩을 설치한 PC에서 확인할 예정입니다. M2는 슬랙 드래그 전송 확인만 남았습니다. 알려진 문제: OCR을 한 번 돌린 뒤 대기 메모리가 약 36MB로 예산(30MB)을 조금 넘습니다(OCR 엔진을 쉴 때 해제해 50MB에서 줄임). (진행 상황이 바뀌면 이 줄을 갱신합니다.)

마일스톤 범위 밖의 기능을 미리 만들지 않습니다. 필요해 보이면 TODO 주석이나 이슈로 남깁니다.

## 8. 하지 말 것
- "Sukurini" 이름이나 원작 아이콘·문구를 쓰지 않습니다. (원작 Apache-2.0 라이선스에 이름이 포함되지 않음)
- 원작 Swift 코드를 옮겨 오지 않습니다. 기능 명세만 참고합니다.
- 텔레메트리, 네트워크 전송을 넣지 않습니다. 업데이터(M6)만 예외입니다.
- 사용자에게 묻지 않고 새 크레이트 의존성을 대량으로 추가하지 않습니다. 하나를 추가할 때도 이유를 커밋 메시지에 적습니다.
