"""브랜드 마크(접시에 올린 토마토, 위에서 본 모습)로 앱 아이콘과 트레이 아이콘을 만듭니다.

개발용 도구입니다(Pillow 필요). 앱 빌드에는 쓰지 않고, 결과 PNG/ICO를 커밋합니다.

    python tools/make_icons.py app/icons

- 앱 아이콘 `app/icons/*`: #F1E8E1 스퀴클(모서리 25%, #E9E2DD 테두리) 위에 마크 75%.
  `.ico` 안의 20px 이하는 트레이처럼 단순화한 접시(접시 + 토마토 + 꼭지 점)를 씁니다.
- 트레이 아이콘 `app/icons/tray/{name}-{16,20,24,32}.png`. 모든 크기가 화면에서는 논리 16px로 보입니다.
  - `idle-dark` / `idle-light`: 대기 "빈 접시". 흰 접시 + 테두리 선(rim).
  - `new` / `new-light`: 새 스크린샷 "접시에 올라옴". 흰 접시 + 토마토 + 꼭지 점.
  - `new-pulse-1..6` / `new-light-pulse-1..6`: "익음" 모션. 접시 밖으로 Tomato 고리 한 줄이
    퍼지며 사라집니다(100ms × 6 = 600ms).
  - `reading-dark-{0,10,..,100}` / `reading-light-{..}`: "글자 읽는 중". 대기 접시 안쪽에 2px 고리를 두고,
    12시 방향부터 시계 방향으로 Tomato 호가 진행률(10% 단위)만큼 찹니다. 나머지는 rim 색 트랙입니다.
  - `resting-dark` / `resting-light`: "쉬는 중"(전원 정책으로 글자 읽기를 멈춤). 접시를 채우지 않고 바깥 원을
    점선으로, 안쪽 rim은 대기와 같게 그린 뒤 전체를 50% 투명하게 합니다.
  `-light`는 밝은 작업 표시줄용입니다. 흰 접시가 묻히지 않게 Soil 윤곽을 두르고 rim을 진하게 합니다.
  `new`, `new-pulse-N`처럼 접미사가 없는 이름은 어두운 작업 표시줄용입니다.
"""
import sys
from pathlib import Path
from PIL import Image, ImageChops, ImageDraw

def rgb(h: str, a: int = 255):
    return (int(h[1:3], 16), int(h[3:5], 16), int(h[5:7], 16), a)

TOMATO, LEAF, WHITE = rgb("#D63A24"), rgb("#3F8A3F"), rgb("#FFFFFF")
LEAF_DOT = rgb("#5DBB5D")      # 트레이·작은 아이콘의 꼭지 점
PLATE_LINE = rgb("#E3DDD8")    # 마크: 접시 가장자리와 rim
TILE, TILE_LINE = rgb("#F1E8E1"), rgb("#E9E2DD")  # 앱 아이콘 스퀴클
SOIL = rgb("#1D1715")
RIM_DARK, RIM_LIGHT = rgb("#CFC5BF"), rgb("#8A807C")  # 트레이 rim (어두운 / 밝은 작업 표시줄)
STAR = [(12.00, 9.30), (12.65, 11.11), (14.57, 11.17), (13.05, 12.34), (13.59, 14.18),
        (12.00, 13.10), (10.41, 14.18), (10.95, 12.34), (9.43, 11.17), (11.35, 11.11)]
SS = 8  # 슈퍼샘플링

class Canvas:
    """24 단위 좌표로 그리는 슈퍼샘플링 캔버스. `scale`·`off`로 마크를 줄이거나 옮깁니다."""

    def __init__(self, size: int, scale: float = 1.0):
        self.size, self.S = size, size * SS
        self.img = Image.new("RGBA", (self.S, self.S), (0, 0, 0, 0))
        self.k = self.S / 24 * scale
        self.off = self.S * (1 - scale) / 2

    def P(self, x, y):
        return (self.off + x * self.k, self.off + y * self.k)

    def box(self, r):
        (x0, y0), (x1, y1) = self.P(12 - r, 12 - r), self.P(12 + r, 12 + r)
        return (x0, y0, x1, y1)

    def disc(self, r, color):
        ImageDraw.Draw(self.img).ellipse(self.box(r), fill=color)

    def ring(self, r, w, color):
        """중심 반지름 r, 굵기 w인 고리. 안쪽은 아래 그림을 그대로 둡니다."""
        layer = Image.new("RGBA", self.img.size, (0, 0, 0, 0))
        d = ImageDraw.Draw(layer)
        d.ellipse(self.box(r + w / 2), fill=color)
        d.ellipse(self.box(max(r - w / 2, 0)), fill=(0, 0, 0, 0))
        self.img.alpha_composite(layer)

    def arc(self, r, w, color, frac):
        """ring과 같은 고리를 12시 방향부터 시계 방향으로 frac(0~1)만큼만 그립니다."""
        if frac <= 0:
            return
        layer = Image.new("RGBA", self.img.size, (0, 0, 0, 0))
        d = ImageDraw.Draw(layer)
        d.ellipse(self.box(r + w / 2), fill=color)
        d.ellipse(self.box(max(r - w / 2, 0)), fill=(0, 0, 0, 0))
        if frac < 1:
            mask = Image.new("L", self.img.size, 0)
            ImageDraw.Draw(mask).pieslice(self.box(r + w), -90, -90 + 360 * frac, fill=255)
            layer.putalpha(ImageChops.multiply(layer.getchannel("A"), mask))
        self.img.alpha_composite(layer)

    def dashed_ring(self, r, w, color, dashes):
        """ring과 같은 고리를 dashes개의 점선으로(선과 틈 절반씩). 12시 방향에 선 하나가 가운데 옵니다."""
        layer = Image.new("RGBA", self.img.size, (0, 0, 0, 0))
        d = ImageDraw.Draw(layer)
        d.ellipse(self.box(r + w / 2), fill=color)
        d.ellipse(self.box(max(r - w / 2, 0)), fill=(0, 0, 0, 0))
        mask = Image.new("L", self.img.size, 0)
        md = ImageDraw.Draw(mask)
        step = 360 / dashes
        for i in range(dashes):
            start = -90 - step / 4 + i * step
            md.pieslice(self.box(r + w), start, start + step / 2, fill=255)
        layer.putalpha(ImageChops.multiply(layer.getchannel("A"), mask))
        self.img.alpha_composite(layer)

    def fade(self, opacity):
        """그림 전체의 불투명도를 opacity(0~1)배로 줄입니다."""
        a = self.img.getchannel("A").point(lambda v: round(v * opacity))
        self.img.putalpha(a)

    def star(self, color, stroke):
        d = ImageDraw.Draw(self.img)
        pts = [self.P(x, y) for x, y in STAR]
        d.polygon(pts, fill=color)
        width = max(1, round(stroke * self.k))
        d.line(pts + pts[:1], fill=color, width=width, joint="curve")
        for x, y in pts:  # 둥근 모서리
            d.ellipse((x - width / 2, y - width / 2, x + width / 2, y + width / 2), fill=color)

    def done(self, resample=Image.BOX):
        return self.img.resize((self.size, self.size), resample)

# --- 앱 아이콘 ---------------------------------------------------------------------------
def render(size: int) -> Image.Image:
    c = Canvas(size, scale=0.75)
    d = ImageDraw.Draw(c.img)
    border = max(SS, round(c.S / 32))  # 32px에서 1px, 비율 유지
    d.rounded_rectangle((0, 0, c.S - 1, c.S - 1), radius=c.S * 0.25, fill=TILE,
                        outline=TILE_LINE, width=border)
    if size <= 20:
        # 별 꼭지와 얇은 rim이 뭉개지는 크기: 트레이처럼 단순화
        c.disc(10.5 + 0.5, PLATE_LINE)
        c.disc(10.5, WHITE)
        c.disc(7, TOMATO)
        c.disc(2, LEAF_DOT)
    else:
        c.disc(11 + 0.4, PLATE_LINE)  # 접시 (stroke 0.8을 가운데 정렬)
        c.disc(11 - 0.4, WHITE)
        c.ring(8.7, 0.7, PLATE_LINE)  # 접시 rim
        c.disc(6.6, TOMATO)
        c.star(LEAF, 0.5)
    return c.done(Image.LANCZOS)

# --- 트레이 (DESIGN.md §9, §5 "익음") ------------------------------------------------------
# 디자인 시안은 접시 r=10.5지만, 퍼지는 고리가 아이콘 안에 머물도록 모든 트레이 아이콘에서
# 접시를 r=9로 줄입니다(상태 사이에 크기가 튀지 않게 똑같이). 16px에서 1 단위 = 2/3px이고,
# 선은 16px 픽셀 경계에 맞췄습니다.
TRAY_SIZES = [16, 20, 24, 32]
T_PLATE = 9.0       # 16px에서 반지름 6px
T_TOMATO = 6.0      # 시안 7 × (9 / 10.5), 16px에서 4px
T_DOT = 1.75        # 시안 2 × (9 / 10.5)
T_LINE = 1.5        # rim·윤곽 굵기, 16px에서 1px
T_RIM_DARK = 6.0    # rim 중심 반지름, 16px에서 3.5~4.5px
T_RIM_LIGHT = 5.25  # 윤곽(5~6px) 안쪽에 1px 틈을 두려고 조금 안쪽(3~4px)
PULSE_FRAMES = 6    # 100ms × 6 = 600ms
# 읽는 중 진행률 고리: 16px에서 2px 굵기. 접시 가장자리(밝은 벌은 윤곽)와 1px 틈을 둡니다.
T_READ_W = 3.0
T_READ_DARK = 6.0   # 16px에서 3~5px (접시 가장자리 6px)
T_READ_LIGHT = 4.5  # 16px에서 2~4px (Soil 윤곽 5~6px)
READING_STEPS = 10  # 0%, 10%, …, 100%
# 쉬는 중: 접시 가장자리(16px에서 5~6px)에 1px 점선 8개, 전체 50% 투명.
RESTING_DASHES = 8
RESTING_OPACITY = 0.5

def tray_plate(c: Canvas, light: bool):
    if light:
        c.disc(T_PLATE, SOIL)
        c.disc(T_PLATE - T_LINE, WHITE)
    else:
        c.disc(T_PLATE, WHITE)

def tray_idle(size: int, light: bool) -> Image.Image:
    c = Canvas(size)
    tray_plate(c, light)
    c.ring(T_RIM_LIGHT if light else T_RIM_DARK, T_LINE, RIM_LIGHT if light else RIM_DARK)
    return c.done()

def tray_reading(size: int, light: bool, frac: float) -> Image.Image:
    c = Canvas(size)
    tray_plate(c, light)
    r = T_READ_LIGHT if light else T_READ_DARK
    c.ring(r, T_READ_W, RIM_LIGHT if light else RIM_DARK)
    c.arc(r, T_READ_W, TOMATO, frac)
    return c.done()

def tray_resting(size: int, light: bool) -> Image.Image:
    c = Canvas(size)
    c.dashed_ring(T_PLATE - T_LINE / 2, T_LINE, SOIL if light else WHITE, RESTING_DASHES)
    c.ring(T_RIM_LIGHT if light else T_RIM_DARK, T_LINE, RIM_LIGHT if light else RIM_DARK)
    c.fade(RESTING_OPACITY)
    return c.done()

def tray_new(size: int, light: bool, pulse: float | None = None) -> Image.Image:
    """pulse가 주어지면(0~1) 접시 밖으로 퍼지는 고리를 함께 그립니다."""
    c = Canvas(size)
    if pulse is not None:
        w = max(1.2, 24 / size)  # 최소 1px
        start, end = T_PLATE - w / 2, 12 - w / 2  # 고리 중심: 접시 가장자리 → 아이콘 가장자리
        ease = 1 - (1 - pulse) ** 3  # ease-out
        alpha = round(255 * (1 - pulse) ** 1.5)
        c.ring(start + (end - start) * ease, w, TOMATO[:3] + (alpha,))
    tray_plate(c, light)
    c.disc(T_TOMATO, TOMATO)
    c.disc(T_DOT, LEAF_DOT)
    return c.done()

def write_tray(out: Path):
    out.mkdir(parents=True, exist_ok=True)
    for size in TRAY_SIZES:
        for light, idle, new in ((False, "idle-dark", "new"), (True, "idle-light", "new-light")):
            tray_idle(size, light).save(out / f"{idle}-{size}.png")
            tray_new(size, light).save(out / f"{new}-{size}.png")
            for i in range(PULSE_FRAMES):
                # 첫 프레임은 고리가 접시에서 막 떨어지는 순간, 마지막 프레임은 거의 사라진 순간.
                t = (i + 1) / (PULSE_FRAMES + 1)
                tray_new(size, light, t).save(out / f"{new}-pulse-{i + 1}-{size}.png")
            theme = "light" if light else "dark"
            for step in range(READING_STEPS + 1):
                pct = step * 100 // READING_STEPS
                tray_reading(size, light, step / READING_STEPS).save(
                    out / f"reading-{theme}-{pct}-{size}.png")
            tray_resting(size, light).save(out / f"resting-{theme}-{size}.png")

out = Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)
for name, size in {"32x32.png": 32, "128x128.png": 128, "128x128@2x.png": 256, "icon.png": 512}.items():
    render(size).save(out / name)
sizes = [16, 20, 24, 32, 40, 48, 64, 256]
frames = [render(s) for s in sizes]
frames[-1].save(out / "icon.ico", sizes=[(s, s) for s in sizes], append_images=frames[:-1])
write_tray(out / "tray")
print("ok")
