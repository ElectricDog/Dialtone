"""Draws the taskbar menu icons. Needs Pillow. Run from the repository root."""
from PIL import Image, ImageDraw

MINT = (38, 176, 130, 255)  # readable on light and dark menus
S = 256


def play_pause(d):
    d.polygon([(28, 48), (28, 208), (138, 128)], fill=MINT)
    d.rounded_rectangle((156, 48, 184, 208), 8, fill=MINT)
    d.rounded_rectangle((204, 48, 232, 208), 8, fill=MINT)


def next_song(d):
    d.polygon([(44, 44), (44, 212), (172, 128)], fill=MINT)
    d.rounded_rectangle((180, 44, 212, 212), 8, fill=MINT)


def heart(d):
    d.ellipse((28, 44, 138, 154), fill=MINT)
    d.ellipse((118, 44, 228, 154), fill=MINT)
    d.polygon([(40, 128), (216, 128), (128, 224)], fill=MINT)


def mini(d):
    d.rounded_rectangle((24, 44, 232, 212), 20, outline=MINT, width=24)
    d.rounded_rectangle((124, 124, 196, 176), 8, fill=MINT)


def close(d):
    d.line((60, 60, 196, 196), fill=MINT, width=34)
    d.line((196, 60, 60, 196), fill=MINT, width=34)


for name, draw, flip in [
    ("play", play_pause, False),
    ("next", next_song, False),
    ("previous", next_song, True),
    ("like", heart, False),
    ("mini", mini, False),
    ("quit", close, False),
]:
    im = Image.new("RGBA", (S, S))
    draw(ImageDraw.Draw(im))
    if flip:
        im = im.transpose(Image.Transpose.FLIP_LEFT_RIGHT)
    im.resize((32, 32), Image.Resampling.LANCZOS).save(
        f"assets/task-{name}.ico",
        sizes=[(16, 16), (20, 20), (24, 24), (32, 32)],
        append_images=[im.resize((n, n), Image.Resampling.LANCZOS) for n in (16, 20, 24)],
        bitmap_format="bmp",
    )
