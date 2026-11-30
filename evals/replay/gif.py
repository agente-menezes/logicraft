"""Compose a replay's native Logicraft captures and activity into a GIF."""

import io
from functools import lru_cache

from core import HEIGHT, WIDTH, ReplayError


def pillow():
    try:
        from PIL import Image, ImageDraw, ImageFont
    except ImportError as error:
        raise ReplayError("GIF export needs Pillow. Install it with python3 -m pip install Pillow.") from error
    return Image, ImageDraw, ImageFont


def write_gif(replay, destination):
    Image, ImageDraw, ImageFont = pillow()
    if not replay.frames:
        raise ReplayError(replay.capture_error or "This replay has no captured frames.")

    background, panel = "#0d131d", "#141c29"
    white, muted, mint, red = "#eaf0fa", "#aabdd6", "#5de5be", "#f37d8c"
    border = "#2b394c"
    x = WIDTH + 45
    width, height = WIDTH + 322, HEIGHT + 88

    @lru_cache
    def font(size):
        try:
            return ImageFont.load_default(size=size)
        except TypeError:
            return ImageFont.load_default()

    def draw_frame(index):
        capture = replay.frames[index]
        position = capture.position
        frame = Image.new("RGB", (width, height), background)
        draw = ImageDraw.Draw(frame)

        def label(point, text, size, color=white, max_width=None):
            face = font(size)
            if max_width and draw.textlength(text, font=face) > max_width:
                while text and draw.textlength(text + "…", font=face) > max_width:
                    text = text[:-1]
                text += "…"
            draw.text(point, text, font=face, fill=color)

        label((16, 11), "LOGICRAFT  /  BENCHMARK REPLAY", 13, mint)
        label((16, 31), replay.metadata["title"], 28, max_width=WIDTH)
        with Image.open(capture.path) as screenshot:
            frame.paste(screenshot, (16, 72))
        draw.rounded_rectangle((x - 13, 72, width - 16, height - 16), 9,
                               fill=panel, outline=border)
        label((x, 92), "Recorded tool calls", 23)
        label((x, 126), f"{position} / {len(replay.calls)} calls replayed", 15, muted)
        start = max(0, position - 7)
        for offset, call in enumerate(replay.calls[start:start + 12]):
            number = start + offset + 1
            y = 167 + 34 * offset
            outcome = replay.outcomes[number - 1] if number <= position else None
            tint = muted
            if number == position:
                draw.rounded_rectangle((x - 4, y - 4, width - 28, y + 24), 4, fill="#20354b")
                tint = white
            if outcome:
                tint = red if outcome["actual"] == "error" or outcome["diverged"] else mint
            label((x + 3, y), f"{number:02}   {call.name}", 16, tint, width - x - 34)
        if position:
            outcome = replay.outcomes[position - 1]
            label((x, 608), "Outcome changed" if outcome["diverged"]
                  else "Tool error" if outcome["actual"] == "error" else "Tool completed",
                  16, red if outcome["diverged"] or outcome["actual"] == "error" else mint)
        draw.line((x, height - 57, width - 29, height - 57), fill=border, width=4)
        fraction = position / len(replay.calls)
        if fraction:
            draw.line((x, height - 57, x + (width - x - 29) * fraction, height - 57),
                      fill=mint, width=4)
        return frame

    last = len(replay.frames) - 1
    samples = sorted({i * last // 5 for i in range(6)})
    swatches = Image.new("RGB", (width, height * len(samples)))
    for slot, index in enumerate(samples):
        swatches.paste(draw_frame(index), (0, slot * height))
    palette = swatches.quantize(colors=256)
    frames = (draw_frame(index).quantize(palette=palette, dither=Image.Dither.NONE)
              for index in range(last + 1))
    durations = [260] * (last + 1)
    durations[0] = 650
    durations[-1] = 1650
    next(frames).save(destination, format="GIF", append_images=frames, save_all=True,
                      duration=durations, loop=0, optimize=False)
    return last + 1


def gif_bytes(replay):
    destination = io.BytesIO()
    write_gif(replay, destination)
    return destination.getvalue()
