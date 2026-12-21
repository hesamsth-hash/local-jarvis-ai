# Draws the JARVIS icon: a modern, flat reactor mark.
#
#   python native/icons/make-icons.py
#
# It writes the two files the app embeds at build time:
#   native/icons/jarvis-64.rgba   the 64x64 logo in the title bar and top bar
#   native/icons/jarvis.ico       the tray and window icon
#
# The mark is a dark rounded tile with one open ring and a bright core, so it
# still reads at 16 pixels. No text and no fine detail, which is what makes an
# icon look dated when it is small.

import os
from PIL import Image, ImageDraw, ImageFilter

HERE = os.path.dirname(os.path.abspath(__file__))
SIZE = 512
SCALE = 4  # drawn large, then reduced, so the edges stay smooth

W = SIZE * SCALE


def rounded_tile():
    """The dark rounded square the mark sits on."""
    tile = Image.new("RGB", (W, W))
    top = (18, 32, 50)
    bottom = (5, 9, 16)
    draw = ImageDraw.Draw(tile)
    for y in range(W):
        t = y / (W - 1)
        color = tuple(round(top[i] + (bottom[i] - top[i]) * t) for i in range(3))
        draw.line([(0, y), (W, y)], fill=color)
    mask = Image.new("L", (W, W), 0)
    ImageDraw.Draw(mask).rounded_rectangle(
        [0, 0, W - 1, W - 1], radius=int(W * 0.225), fill=255
    )
    out = Image.new("RGBA", (W, W), (0, 0, 0, 0))
    out.paste(tile, (0, 0), mask)
    return out


def ring_gradient():
    """Cyan to blue gradient, used for the ring and for the core."""
    grad = Image.new("RGB", (W, W))
    draw = ImageDraw.Draw(grad)
    left = (94, 234, 212)
    right = (59, 130, 246)
    for x in range(W):
        t = x / (W - 1)
        color = tuple(round(left[i] + (right[i] - left[i]) * t) for i in range(3))
        draw.line([(x, 0), (x, W)], fill=color)
    return grad


def main():
    icon = rounded_tile()
    grad = ring_gradient()

    # Soft halo behind the ring, so the mark glows a little on dark desktops.
    halo = Image.new("L", (W, W), 0)
    pad = int(W * 0.16)
    ImageDraw.Draw(halo).ellipse(
        [pad, pad, W - pad, W - pad], outline=255, width=int(W * 0.10)
    )
    halo = halo.filter(ImageFilter.GaussianBlur(int(W * 0.045)))
    glow = Image.new("RGBA", (W, W), (34, 211, 238, 0))
    glow.putalpha(halo.point(lambda v: int(v * 0.35)))
    icon.alpha_composite(glow)

    # One open ring: a gap at the top right keeps it from looking like a dartboard.
    ring = Image.new("L", (W, W), 0)
    pad = int(W * 0.215)
    ImageDraw.Draw(ring).arc(
        [pad, pad, W - pad, W - pad], start=52, end=380, fill=255, width=int(W * 0.075)
    )
    icon.paste(grad, (0, 0), ring)

    # A thin inner arc, opposite the gap, for depth.
    inner = Image.new("L", (W, W), 0)
    pad = int(W * 0.315)
    ImageDraw.Draw(inner).arc(
        [pad, pad, W - pad, W - pad], start=160, end=290, fill=255, width=int(W * 0.016)
    )
    icon.paste(grad, (0, 0), inner.point(lambda v: int(v * 0.8)))

    # Bright core with a soft edge.
    core = Image.new("L", (W, W), 0)
    r = int(W * 0.105)
    c = W // 2
    ImageDraw.Draw(core).ellipse([c - r, c - r, c + r, c + r], fill=255)
    core_glow = core.filter(ImageFilter.GaussianBlur(int(W * 0.012)))
    icon.paste(grad, (0, 0), core_glow)
    white = Image.new("RGBA", (W, W), (235, 253, 255, 235))
    small = int(W * 0.072)
    inner_core = Image.new("L", (W, W), 0)
    ImageDraw.Draw(inner_core).ellipse(
        [c - small, c - small, c + small, c + small], fill=255
    )
    icon.alpha_composite(Image.composite(white, Image.new("RGBA", (W, W), (0, 0, 0, 0)), inner_core))

    icon = icon.resize((SIZE, SIZE), Image.LANCZOS)

    rgba = icon.resize((64, 64), Image.LANCZOS)
    with open(os.path.join(HERE, "jarvis-64.rgba"), "wb") as handle:
        handle.write(rgba.tobytes())

    icon.save(
        os.path.join(HERE, "jarvis.ico"),
        sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)],
    )
    print("wrote jarvis-64.rgba and jarvis.ico")


if __name__ == "__main__":
    main()
