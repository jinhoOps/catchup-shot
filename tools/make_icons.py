"""DESIGN.md §1-2 마크로 앱 아이콘을 만듭니다: 흰 스퀴클(모서리 25%) 위에 마크 75%.

개발용 도구입니다(Pillow 필요). 앱 빌드에는 쓰지 않고, 결과 PNG/ICO를 커밋합니다.

    python tools/make_icons.py app/icons
"""
import sys
from pathlib import Path
from PIL import Image, ImageDraw

TOMATO, LEAF, WHITE = (0xD6, 0x3A, 0x24, 255), (0x3F, 0x8A, 0x3F, 255), (255, 255, 255, 255)
RING = (0xFF, 0xE3, 0xDB, 255)  # DESIGN.md Ring: 붉은 기가 살짝 도는 흰색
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

out = Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)
for name, size in {"32x32.png": 32, "128x128.png": 128, "128x128@2x.png": 256, "icon.png": 512}.items():
    render(size).save(out / name)
sizes = [16, 20, 24, 32, 40, 48, 64, 256]
frames = [render(s) for s in sizes]
frames[-1].save(out / "icon.ico", sizes=[(s, s) for s in sizes], append_images=frames[:-1])
print("ok")
