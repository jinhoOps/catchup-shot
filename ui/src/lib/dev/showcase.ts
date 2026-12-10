// 개발 전용: README 이미지용 데모 스크린샷(`?demo=1`). 실제 화면처럼 보이는 썸네일과 그에 맞는 OCR 글자를 줍니다.
// tools/readme-shots.mjs가 이 모드로 찍습니다. 프로덕션 번들에는 들어가지 않습니다(dev/mock.ts에서만 import).
// 썸네일은 320×200 SVG입니다. <img> 안의 SVG는 웹 글꼴을 못 읽어서 Windows 기본 글꼴을 씁니다.

export interface Scene {
  /** 320×200 좌표계의 SVG 본문(<svg> 태그 안쪽). */
  body: string;
  /** 검색 목이 쓰는 OCR 줄. */
  lines: string[];
  width: number;
  height: number;
}

const SANS = `'Malgun Gothic','Segoe UI','Yu Gothic UI',sans-serif`;
const MONO = `Consolas,'Cascadia Mono',monospace`;

const text = (x: number, y: number, s: string, size: number, fill: string, extra = "") =>
  `<text x="${x}" y="${y}" font-family="${SANS}" font-size="${size}" fill="${fill}" ${extra}>${s}</text>`;
const mono = (x: number, y: number, s: string, size: number, fill: string) =>
  `<text x="${x}" y="${y}" font-family="${MONO}" font-size="${size}" fill="${fill}">${s}</text>`;
const rect = (x: number, y: number, w: number, h: number, fill: string, rx = 0, extra = "") =>
  `<rect x="${x}" y="${y}" width="${w}" height="${h}" rx="${rx}" fill="${fill}" ${extra}/>`;
const check = (cx: number, cy: number, r: number, bg: string, fg: string) =>
  `<circle cx="${cx}" cy="${cy}" r="${r}" fill="${bg}"/>` +
  `<path d="M${cx - r * 0.45} ${cy} l${r * 0.3} ${r * 0.32} l${r * 0.6} ${-r * 0.62}" stroke="${fg}" stroke-width="${r * 0.22}" fill="none" stroke-linecap="round" stroke-linejoin="round"/>`;

export const SCENES: Scene[] = [
  {
    // 결제 완료 영수증
    width: 1920,
    height: 1080,
    lines: ["결제 완료", "합계 32,000원 · 카드 결제", "영수증 번호 2026-1207-88 합계 32,000원"],
    body:
      rect(0, 0, 320, 200, "#F4F1EC") +
      rect(58, 20, 204, 162, "#FFFFFF", 8, `stroke="#E8E2DC"`) +
      check(160, 46, 11, "#E3F1E6", "#2F8F4E") +
      text(160, 80, "결제 완료", 15, "#231C1A", `font-weight="700" text-anchor="middle"`) +
      text(160, 97, "합계 32,000원 · 카드 결제", 9, "#7A706B", `text-anchor="middle"`) +
      rect(74, 108, 172, 1, "#EEE9E4") +
      text(76, 126, "영수증 번호", 8.5, "#7A706B") +
      text(244, 126, "2026-1207-88", 8.5, "#231C1A", `font-weight="700" text-anchor="end"`) +
      text(76, 142, "결제 수단", 8.5, "#7A706B") +
      text(244, 142, "토마토페이 **** 4821", 8.5, "#231C1A", `font-weight="700" text-anchor="end"`) +
      rect(74, 156, 172, 10, "#FBF3EF", 3),
  },
  {
    // 메신저 대화
    width: 2560,
    height: 1440,
    lines: ["민지", "점심 정산 금액 확인했어?", "방금 결제 완료했어! 영수증 보내 줄게", "고마워 바로 확인했어"],
    body:
      rect(0, 0, 320, 200, "#B7C8DB") +
      rect(0, 0, 320, 30, "#A3B6CC") +
      `<circle cx="20" cy="15" r="8" fill="#6C7F99"/>` +
      text(34, 19, "민지", 10, "#1F2A37", `font-weight="700"`) +
      rect(14, 44, 140, 24, "#FFFFFF", 7) +
      text(24, 60, "점심 정산 금액 확인했어?", 9, "#222") +
      rect(112, 80, 194, 24, "#FEE500", 7) +
      text(122, 96, "방금 결제 완료했어! 영수증 보내 줄게", 9, "#222", `font-weight="700"`) +
      rect(14, 116, 128, 24, "#FFFFFF", 7) +
      text(24, 132, "고마워 바로 확인했어", 9, "#222") +
      rect(0, 168, 320, 32, "#FFFFFF") +
      rect(10, 178, 250, 12, "#EEF1F4", 4) +
      rect(268, 177, 42, 14, "#FEE500", 4),
  },
  {
    // 터미널 테스트 결과
    width: 1920,
    height: 1080,
    lines: ["cargo test --workspace", "test result: ok. 142 passed; 0 failed", "Deploy succeeded on main (3m 12s)"],
    body:
      rect(0, 0, 320, 200, "#1E2230") +
      rect(0, 0, 320, 22, "#2A2F3F") +
      `<circle cx="12" cy="11" r="4" fill="#FF5F57"/><circle cx="24" cy="11" r="4" fill="#FEBC2E"/><circle cx="36" cy="11" r="4" fill="#28C840"/>` +
      mono(50, 15, "pwsh — cargo test --workspace", 8, "#9AA3B5") +
      mono(14, 44, "$ cargo test --workspace", 9, "#7FB7FF") +
      mono(14, 62, "Compiling catchup-core v0.1.3", 8, "#B9C1D0") +
      mono(14, 76, "Compiling catchup-index v0.1.3", 8, "#B9C1D0") +
      mono(14, 90, "Finished `test` profile [unoptimized]", 8, "#B9C1D0") +
      mono(14, 110, "Running unittests src/lib.rs", 8, "#E5E9F0") +
      rect(10, 122, 300, 20, "#24452F", 3) +
      mono(16, 136, "test result: ok. 142 passed; 0 failed", 8.5, "#8EE59F") +
      mono(14, 162, "0 ignored; 0 measured; finished in 1.84s", 7.5, "#6E778A"),
  },
  {
    // 주문 현황 차트
    width: 1920,
    height: 1080,
    lines: ["주문 현황 요약", "상태: 결제 완료 12건 · 대기 3건"],
    body:
      rect(0, 0, 320, 200, "#F1F3F7") +
      rect(14, 12, 292, 176, "#FFFFFF", 8, `stroke="#E3E7EE"`) +
      text(28, 36, "주문 현황 요약", 10, "#1F2937", `font-weight="700"`) +
      rect(28, 46, 264, 18, "#FDECEA", 4) +
      `<circle cx="38" cy="55" r="3" fill="#D63A24"/>` +
      text(46, 58.5, "상태: 결제 완료 12건 · 대기 3건", 8.5, "#3A2A28", `font-weight="700"`) +
      [
        [40, 36, "#C9D3E0"],
        [76, 56, "#94A3BA"],
        [112, 72, "#C9D3E0"],
        [148, 82, "#D63A24"],
        [184, 64, "#94A3BA"],
        [220, 48, "#C9D3E0"],
        [256, 66, "#66768F"],
      ]
        .map(([x, h, c]) => rect(Number(x), 172 - Number(h), 24, Number(h), String(c), 2))
        .join(""),
  },
  {
    // 팀 채팅
    width: 1920,
    height: 1080,
    lines: ["#design-review 5 new messages", "트레이 아이콘 다크/라이트 톤 확인!", "tray-icons-v2.png"],
    body:
      rect(0, 0, 320, 200, "#FFFFFF") +
      rect(0, 0, 76, 200, "#3F1D3B") +
      text(10, 22, "Catchup HQ", 9, "#FFFFFF", `font-weight="700"`) +
      rect(4, 34, 68, 14, "#2E6FD8", 3) +
      text(10, 44, "# design-review", 7.5, "#FFFFFF") +
      text(10, 62, "# release-v0.1", 7.5, "#CBB8C9") +
      text(10, 78, "# engineering", 7.5, "#CBB8C9") +
      text(88, 22, "# design-review", 9.5, "#1D1C1D", `font-weight="700"`) +
      rect(76, 32, 244, 1, "#E8E8E8") +
      rect(88, 46, 20, 20, "#D63A24", 4) +
      text(116, 54, "Jinho 14:12", 8, "#1D1C1D", `font-weight="700"`) +
      text(116, 67, "트레이 아이콘 다크/라이트 톤 확인!", 8.5, "#1D1C1D") +
      rect(116, 78, 150, 44, "#FFFFFF", 6, `stroke="#DDDDDD"`) +
      `<circle cx="134" cy="100" r="8" fill="#D63A24"/>` +
      text(150, 97, "tray-icons-v2.png", 8, "#1D1C1D", `font-weight="700"`) +
      text(150, 110, "5 new messages · 2 reactions", 6.5, "#7A7A7A"),
  },
  {
    // 로드맵 체크리스트
    width: 2560,
    height: 1440,
    lines: ["회의록 — 3분기 로드맵 정리, 담당자 확인 필요", "Windows.Media.Ocr 다국어 인덱싱", "무손실 WebP 자동 절약 및 픽셀 검증"],
    body:
      rect(0, 0, 320, 200, "#FFFFFF") +
      rect(0, 0, 320, 20, "#F5F3F0") +
      text(12, 14, "Workspace / Roadmap / Q3", 7.5, "#8A817C") +
      text(20, 46, "3분기 로드맵 정리", 13, "#231C1A", `font-weight="700"`) +
      [
        ["Windows.Media.Ocr 다국어 인덱싱", true],
        ["무손실 WebP 자동 절약 및 픽셀 검증", true],
        ["담당자 확인 필요 — 릴리스 노트 검토", false],
      ]
        .map(([s, done], i) => {
          const y = 68 + i * 22;
          const box = done
            ? rect(20, y - 9, 11, 11, "#2E6FD8", 2) +
              `<path d="M22.5 ${y - 3.5} l2.5 2.5 l4 -4.5" stroke="#fff" stroke-width="1.6" fill="none"/>`
            : rect(20, y - 9, 11, 11, "#FFFFFF", 2, `stroke="#9AA0A6"`);
          return box + text(38, y, String(s), 8.5, "#2B2B2B");
        })
        .join("") +
      rect(20, 140, 280, 18, "#F3F1EE", 4) +
      text(28, 152, "다음 주 수요일 오전 10시 디자인 리뷰", 7.5, "#8A817C"),
  },
  {
    // 주문 확인
    width: 1920,
    height: 1080,
    lines: ["ORDER #2026-8841", "주문이 결제 완료되었습니다", "배송 조회: 내일 오전 도착 예정입니다", "배송지: 서울특별시 강남구"],
    body:
      rect(0, 0, 320, 200, "#EEF1F5") +
      rect(30, 14, 260, 172, "#FFFFFF", 8) +
      rect(30, 14, 260, 26, "#1E2A3B", 8) +
      rect(30, 30, 260, 10, "#1E2A3B") +
      text(42, 31, "ORDER #2026-8841", 8.5, "#FFFFFF", `font-weight="700"`) +
      text(42, 62, "주문이 결제 완료되었습니다", 11.5, "#1F2937", `font-weight="700"`) +
      text(42, 78, "내일 오전 도착 예정 · 배송 준비 중", 8, "#6B7280") +
      rect(42, 92, 236, 22, "#F6F7F9", 4, `stroke="#E3E7EE"`) +
      text(50, 106.5, "기계식 키보드 저소음 적축 (1개)", 8, "#374151") +
      rect(42, 122, 236, 22, "#F6F7F9", 4, `stroke="#E3E7EE"`) +
      text(50, 136.5, "배송지: 서울특별시 강남구", 8, "#374151"),
  },
  {
    // 열차 시간표
    width: 1920,
    height: 1080,
    lines: ["東京駅 3番線 快速 発車時刻 14:32", "山手線・京浜東北線 発車時刻", "14:39 各駅停車 品川行"],
    body:
      rect(0, 0, 320, 200, "#F3F5F4") +
      rect(14, 12, 292, 176, "#FFFFFF", 8, `stroke="#DDE3E0"`) +
      rect(14, 12, 292, 28, "#1A8F5A", 8) +
      rect(14, 30, 292, 10, "#1A8F5A") +
      text(26, 31, "東京駅 3番線 快速", 9.5, "#FFFFFF", `font-weight="700"`) +
      text(294, 31, "14:32", 9.5, "#FFFFFF", `font-weight="700" text-anchor="end"`) +
      text(26, 60, "山手線・京浜東北線 発車時刻", 9, "#1F2937", `font-weight="700"`) +
      rect(26, 72, 268, 22, "#E8F5EE", 4) +
      text(34, 86.5, "14:32  快速 大船行 (4番ホーム)", 8, "#1A6B45") +
      rect(26, 102, 268, 22, "#F4F6F5", 4) +
      text(34, 116.5, "14:39  各駅停車 品川行", 8, "#374151"),
  },
  {
    // CI 결과
    width: 1920,
    height: 1080,
    lines: ["All checks have passed", "Deploy succeeded on main (3m 12s)"],
    body:
      `<defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#3A3F47"/><stop offset="1" stop-color="#22262C"/></linearGradient></defs>` +
      rect(0, 0, 320, 200, "url(#g)") +
      rect(16, 18, 288, 150, "#2D3239", 8, `stroke="#454B54"`) +
      check(38, 42, 8, "#2F8F4E", "#FFFFFF") +
      text(54, 46, "All checks have passed", 10, "#F0F3F6", `font-weight="700"`) +
      text(30, 72, "3 successful checks", 8, "#9BA4AE") +
      [0, 1, 2]
        .map(
          (i) =>
            check(36, 94 + i * 20, 5, "#2F8F4E", "#FFFFFF") +
            text(48, 97 + i * 20, ["CI / check (windows-latest)", "CI / portable (ubuntu-latest)", "Release / release"][i] ?? "", 7.5, "#C9D1D9"),
        )
        .join(""),
  },
  {
    // 청구서
    width: 2560,
    height: 1440,
    lines: ["Invoice #4821 Total $129.00 Due Dec 15", "Cloud Hosting Plan $99.00", "PAID"],
    body:
      rect(0, 0, 320, 200, "#F2F2F0") +
      rect(34, 12, 252, 176, "#FFFFFF", 4, `stroke="#E2E2DF"`) +
      text(52, 40, "INVOICE #4821", 10, "#3A3A3A", `font-weight="700" letter-spacing="1"`) +
      text(268, 40, "PAID", 9, "#D63A24", `font-weight="700" text-anchor="end"`) +
      rect(52, 52, 216, 1, "#ECECEA") +
      text(52, 72, "Cloud Hosting Plan", 8.5, "#555") +
      text(268, 72, "$99.00", 8.5, "#333", `text-anchor="end"`) +
      text(52, 90, "Backup Storage 200 GB", 8.5, "#555") +
      text(268, 90, "$30.00", 8.5, "#333", `text-anchor="end"`) +
      rect(52, 104, 216, 1, "#ECECEA") +
      text(52, 124, "Total", 9.5, "#222", `font-weight="700"`) +
      text(268, 124, "$129.00", 9.5, "#222", `font-weight="700" text-anchor="end"`) +
      text(52, 146, "Due Dec 15", 8, "#8A8A8A"),
  },
  {
    // 메모리 그래프
    width: 1920,
    height: 1080,
    lines: ["메모리 사용량 (대기 시)", "24.2 MB"],
    body:
      rect(0, 0, 320, 200, "#F7F6F4") +
      rect(14, 12, 292, 176, "#FFFFFF", 8, `stroke="#E8E4E0"`) +
      text(28, 38, "메모리 사용량 (대기 시)", 9.5, "#3B3330", `font-weight="700"`) +
      text(292, 38, "24.2 MB", 10, "#2F8F4E", `font-weight="700" text-anchor="end"`) +
      [70, 100, 130, 160].map((y) => rect(28, y, 264, 1, "#F0ECE8")).join("") +
      `<path d="M28 150 C 60 148, 80 120, 110 126 S 160 150, 190 112 S 250 96, 292 104" stroke="#D63A24" stroke-width="2" fill="none"/>` +
      `<path d="M28 150 C 60 148, 80 120, 110 126 S 160 150, 190 112 S 250 96, 292 104 L292 170 L28 170 Z" fill="#D63A24" opacity="0.08"/>`,
  },
  {
    // 주간 일정
    width: 1920,
    height: 1080,
    lines: ["12월 2주차 일정", "10:00 스탠드업", "13:30 릴리스"],
    body:
      rect(0, 0, 320, 200, "#FFFFFF") +
      text(20, 30, "12월 2주차 일정", 11, "#231C1A", `font-weight="700"`) +
      ["월", "화", "수", "목", "금"]
        .map((d, i) => text(40 + i * 58, 52, d, 8, "#8A817C", `text-anchor="middle"`))
        .join("") +
      rect(16, 58, 288, 1, "#EEE9E4") +
      rect(16, 68, 50, 22, "#E6EEFB", 4) +
      text(21, 82, "10:00 스탠드업", 6.5, "#2E5BB8") +
      rect(74, 68, 50, 22, "#FCE9E6", 4) +
      text(79, 82, "13:30 릴리스", 6.5, "#B23A26") +
      rect(132, 100, 50, 30, "#EAF5EC", 4) +
      text(137, 114, "디자인 리뷰", 6.5, "#2F7A46") +
      rect(190, 68, 50, 22, "#E6EEFB", 4) +
      text(195, 82, "10:00 스탠드업", 6.5, "#2E5BB8") +
      rect(248, 140, 50, 22, "#F3EEFB", 4) +
      text(253, 154, "회고", 6.5, "#6B4BB8"),
  },
];

/** 데모 목록의 k번째(최신순) 장면. */
export const sceneAt = (k: number): Scene => SCENES[k % SCENES.length] as Scene;

function svgOf(scene: Scene, width: number, height: number): string {
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" viewBox="0 0 320 200">${scene.body}</svg>`;
}

/** 갤러리·팝업 썸네일(data: URL). */
export function sceneThumb(scene: Scene): string {
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svgOf(scene, 320, 200))}`;
}

/** 편집기가 여는 원본 이미지: 장면을 width×height PNG로 그립니다. */
export async function scenePng(scene: Scene, width = 1440, height = 900): Promise<ArrayBuffer> {
  const img = new Image();
  img.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svgOf(scene, width, height))}`;
  await img.decode();
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  canvas.getContext("2d")?.drawImage(img, 0, 0, width, height);
  const blob = await new Promise<Blob>((resolve, reject) => {
    canvas.toBlob((b) => (b ? resolve(b) : reject(new Error("demo png failed"))), "image/png");
  });
  return blob.arrayBuffer();
}
