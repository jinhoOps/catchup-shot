"""DESIGN.md §1-2 마크로 앱 아이콘을, §9로 트레이 아이콘을 만듭니다.

개발용 도구입니다(Pillow 필요). 앱 빌드에는 쓰지 않고, 결과 PNG/ICO를 커밋합니다.

    python tools/make_icons.py app/icons

- 앱 아이콘: 흰 스퀴클(모서리 25%) 위에 마크 75%. `app/icons/*`
- 트레이 아이콘: `app/icons/tray/{name}-{16,20,24,32}.png`. 모든 크기가 화면에서는 논리 16px로 보이므로
  20px 이하 규칙(점 꼭지, 고리 1.8)을 모든 크기에 씁니다.
  - `idle-dark` / `idle-light`: 대기. 바깥 원 윤곽 + 안쪽 고리 + 가운데 점, 단색(흰색 / Soil).
  - `new`: 새 스크린샷. Tomato 몸통 + Ring 고리 + Leaf 점.
  - `new-pulse-1..6`: "익음" 모션. 몸통 밖으로 Tomato 고리 한 줄이 퍼지며 사라집니다(100ms × 6 = 600ms).
"""
import sys
from pathlib import Path
from PIL import Image, ImageDraw

TOMATO, LEAF, WHITE = (0xD6, 0x3A, 0x24, 255), (0x3F, 0x8A, 0x3F, 255), (255, 255, 255, 255)
RING = (0xFF, 0xE3, 0xDB, 255)  # DESIGN.md Ring: 붉은 기가 살짝 도는 흰색
SOIL = (0x1D, 0x17, 0x15, 255)
STAR = [(12, 8.4), (12.85, 10.83), (15.42, 10.89), (13.38, 12.45), (14.12, 14.91), (12, 13.45),
        (9.88, 14.91), (10.62, 12.45), (8.58, 10.89), (11.15, 10.83)]
SS = 8  # 슈퍼샘플링

def render(size: int, squircle: bool = True) -> Image.Image:
    S = size * SS
    img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    if squircle:
        d.rounded_rectangle((0, 0, S - 1, S - 1), radius=S * 0.25, fill=WHITE)
        k, off = S * 0.75 / 24, S * 0.125
    else:
        k, off = S / 24, 0
    P = lambda x, y: (off + x * k, off + y * k)
    def circle(r, **kw):
        (x0, y0), (x1, y1) = P(12 - r, 12 - r), P(12 + r, 12 + r)
        d.ellipse((x0, y0, x1, y1), **kw)
    small = size <= 20
    circle(10.5, fill=TOMATO)
    ring = 1.8 if small else 1.3
    circle(6.6 + ring / 2, fill=RING)
    circle(6.6 - ring / 2, fill=TOMATO)
    if small:
        circle(2.2, fill=LEAF)
    else:
        d.polygon([P(x, y) for x, y in STAR], fill=LEAF, outline=LEAF, width=max(1, round(0.6 * k)))
    return img.resize((size, size), Image.LANCZOS)

# --- 트레이 (DESIGN.md §9, §5 "익음") ------------------------------------------------------
# 24 단위 좌표. 퍼지는 고리가 아이콘 안에 머물도록 몸통을 마크(10.5)보다 조금 줄이고,
# 대기·새 스크린샷·모션 프레임 모두 같은 몸통 크기를 써서 전환할 때 크기가 튀지 않게 합니다.
TRAY_SIZES = [16, 20, 24, 32]
T_BODY = 9.0              # 몸통 반지름 (16px에서 6px)
T_RING = 5.25             # 안쪽 고리 중심 반지름 (16px에서 3~4px 사이에 딱 맞음)
T_RING_W = 1.8            # 새 스크린샷 안쪽 고리 굵기(작은 크기 규칙)
T_DOT = 2.2               # 가운데 점 반지름(지름 4.4)
# 대기 상태는 단색 선 세 겹이 16px 안에 들어가야 해서 선을 1px(1.5 단위)에 맞춥니다.
T_IDLE_W = 1.5
PULSE_FRAMES = 6          # 100ms × 6 = 600ms

# 작은 아이콘은 LANCZOS의 링잉(가장자리 번짐)이 눈에 띄어서 면적 평균(BOX)으로 줄입니다.
def tray_canvas(size: int):
    S = size * SS
    img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    k = S / 24
    def annulus(r_out, r_in, color):
        """r_out~r_in 사이를 color로 칠합니다. 안쪽은 투명하게 비웁니다."""
        layer = Image.new("RGBA", (S, S), (0, 0, 0, 0))
        ld = ImageDraw.Draw(layer)
        ld.ellipse(box(r_out), fill=color)
        if r_in > 0:
            ld.ellipse(box(r_in), fill=(0, 0, 0, 0))
        img.alpha_composite(layer)
    def box(r):
        return (12 * k - r * k, 12 * k - r * k, 12 * k + r * k, 12 * k + r * k)
    def disc(r, color):
        ImageDraw.Draw(img).ellipse(box(r), fill=color)
    return img, annulus, disc

def tray_idle(size: int, color) -> Image.Image:
    img, annulus, disc = tray_canvas(size)
    annulus(T_BODY, T_BODY - T_IDLE_W, color)
    annulus(T_RING + T_IDLE_W / 2, T_RING - T_IDLE_W / 2, color)
    disc(T_DOT, color)
    return img.resize((size, size), Image.BOX)

def tray_new(size: int, pulse: float | None = None) -> Image.Image:
    """pulse가 주어지면(0~1) 몸통 밖으로 퍼지는 고리를 함께 그립니다."""
    img, annulus, disc = tray_canvas(size)
    if pulse is not None:
        w = max(1.2, 24 / size)  # 최소 1px
        start, end = T_BODY - w / 2, 12 - w / 2  # 고리 중심: 몸통 가장자리 → 아이콘 가장자리
        ease = 1 - (1 - pulse) ** 3  # ease-out
        r = start + (end - start) * ease
        alpha = round(255 * (1 - pulse) ** 1.5)
        annulus(r + w / 2, r - w / 2, TOMATO[:3] + (alpha,))
    disc(T_BODY, TOMATO)
    annulus(T_RING + T_RING_W / 2, T_RING - T_RING_W / 2, RING)
    disc(T_DOT, LEAF)
    return img.resize((size, size), Image.BOX)

def write_tray(out: Path):
    out.mkdir(parents=True, exist_ok=True)
    for size in TRAY_SIZES:
        tray_idle(size, WHITE).save(out / f"idle-dark-{size}.png")
        tray_idle(size, SOIL).save(out / f"idle-light-{size}.png")
        tray_new(size).save(out / f"new-{size}.png")
        for i in range(PULSE_FRAMES):
            # 첫 프레임은 고리가 몸통에서 막 떨어지는 순간, 마지막 프레임은 거의 사라진 순간.
            t = (i + 1) / (PULSE_FRAMES + 1)
            tray_new(size, t).save(out / f"new-pulse-{i + 1}-{size}.png")

out = Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)
for name, size in {"32x32.png": 32, "128x128.png": 128, "128x128@2x.png": 256, "icon.png": 512}.items():
    render(size).save(out / name)
sizes = [16, 20, 24, 32, 40, 48, 64, 256]
frames = [render(s) for s in sizes]
frames[-1].save(out / "icon.ico", sizes=[(s, s) for s in sizes], append_images=frames[:-1])
write_tray(out / "tray")
print("ok")
