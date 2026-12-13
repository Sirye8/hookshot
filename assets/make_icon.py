"""Draws assets/hookshot.ico: snip corners around a hook-shaped upload arrow. Needs Pillow."""
from pathlib import Path

from PIL import Image, ImageDraw

BIG = 1024


def draw(px: int) -> Image.Image:
    small = px <= 24
    im = Image.new("RGBA", (BIG, BIG))
    d = ImageDraw.Draw(im)
    d.rounded_rectangle((32, 32, 992, 992), 220, fill=(24, 33, 44, 255))
    light, accent = (236, 241, 245, 255), (255, 176, 77, 255)
    w = 104 if small else 76

    def line(points, color):
        d.line(points, fill=color, width=w, joint="curve")
        for x, y in (points[0], points[-1]):
            d.ellipse((x - w / 2, y - w / 2, x + w / 2, y + w / 2), fill=color)

    if not small:
        a, b, n = 190, 834, 130
        line([(a, a + n), (a, a), (a + n, a)], light)
        line([(b - n, b), (b, b), (b, b - n)], light)
    # The shaft goes up into an arrow head and curls into a hook at the bottom.
    x, top, low, rad = (600, 190, 600, 130) if small else (580, 300, 590, 104)
    line([(x, top), (x, low)], accent)
    box = (x - 2 * rad - w / 2, low - rad - w / 2, x + w / 2, low + rad + w / 2)
    d.arc(box, 0, 180, fill=accent, width=w)
    end = x - 2 * rad
    d.ellipse((end - w / 2, low - w / 2, end + w / 2, low + w / 2), fill=accent)
    s = 190 if small else 130
    line([(x - s, top + s), (x, top), (x + s, top + s)], accent)
    return im.resize((px, px), Image.LANCZOS)


sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
images = [draw(s) for s in sizes]
out = Path(__file__).parent
images[-1].save(out / "hookshot.ico", sizes=[(s, s) for s in sizes], append_images=images[:-1])
images[-1].save(out / "hookshot.png")
