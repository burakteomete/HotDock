"""Makes pictures of a clip recorded by hdtest (clip-<name>.hdclip): an animated WebP and a
GIF, both `width` pixels wide, plus a few stills to look at.

usage: python3 clip.py <clip.hdclip> <out folder> [width] [first ms] [last ms] [rows off the top] [x0-x1]

width 0 keeps the clip's own size; x0-x1 keeps only those columns; "-" for last ms: to the end.

The clip holds the frames as they were taken (about 30 a second, not quite evenly); the
pictures show them at an even 30 (WebP) and 25 (GIF) a second, each moment showing the
last frame taken by then. Needs numpy and ffmpeg (with libwebp).
"""
import struct
import subprocess
import sys
from pathlib import Path

import numpy as np

clip, out = Path(sys.argv[1]), Path(sys.argv[2])
width = int(sys.argv[3]) if len(sys.argv) > 3 else 1200
first_ms = int(sys.argv[4]) if len(sys.argv) > 4 else 0
last_ms = int(sys.argv[5]) if len(sys.argv) > 5 and sys.argv[5] != '-' else None
cut_top = int(sys.argv[6]) if len(sys.argv) > 6 else 0
columns = tuple(int(n) for n in sys.argv[7].split('-')) if len(sys.argv) > 7 else None
out.mkdir(parents=True, exist_ok=True)
name = clip.stem.removeprefix('clip-')
FPS = 30


def frames(path):
    """Each frame as it was taken: its time (ms) and the whole picture (shared, changing)."""
    with open(path, 'rb') as f:
        if f.read(8) != b'HDCLIP1\0':
            raise SystemExit('not a clip')
        w, h, tw, th = struct.unpack('<4I', f.read(16))
        picture = np.zeros((h, w, 4), np.uint8)
        while True:
            head = f.read(8)
            if len(head) < 8:
                return
            at, count = struct.unpack('<2I', head)
            for _ in range(count):
                column, row = struct.unpack('<2H', f.read(4))
                x0, y0 = column * tw, row * th
                x1, y1 = min(x0 + tw, w), min(y0 + th, h)
                size = (x1 - x0) * (y1 - y0) * 4
                picture[y0:y1, x0:x1] = np.frombuffer(f.read(size), np.uint8).reshape(y1 - y0, x1 - x0, 4)
            yield at, picture


with open(clip, 'rb') as f:
    f.read(8)
    W, H = struct.unpack('<2I', f.read(8))
x0, x1 = columns or (0, W)
kept = x1 - x0
if width == 0:
    width = kept - kept % 2
height = round((H - cut_top) * width / kept / 2) * 2
scale = f'crop={kept}:{H - cut_top}:{x0}:{cut_top},scale={width}:{height}:flags=lanczos'
ffmpeg = subprocess.Popen([
    'ffmpeg', '-v', 'error', '-y',
    '-f', 'rawvideo', '-pix_fmt', 'bgr0', '-s', f'{W}x{H}', '-r', str(FPS), '-i', '-',
    '-filter_complex',
    f'[0:v]{scale},split=3[a][b][c];'
    f'[b]fps=25,split[b1][b2];[b1]palettegen=stats_mode=diff:max_colors=256[p];[b2][p]paletteuse=dither=sierra2_4a:diff_mode=rectangle[g];'
    f'[c]select=not(mod(n\\,45))[s]',
    '-map', '[a]', '-c:v', 'libwebp_anim', '-quality', '82', '-compression_level', '6', '-loop', '0', str(out / f'{name}.webp'),
    '-map', '[g]', '-loop', '0', str(out / f'{name}.gif'),
    '-map', '[s]', '-vsync', 'passthrough', str(out / f'{name}-still-%02d.png'),
], stdin=subprocess.PIPE)

shown = 0
taken = frames(clip)
current = None
try:
    at, picture = next(taken)
    upcoming = (at, picture)
    t = first_ms
    while True:
        # The last frame taken by moment t.
        while upcoming is not None and upcoming[0] <= t:
            current = upcoming[1].tobytes()
            try:
                upcoming = next(taken)
            except StopIteration:
                upcoming = None
        if current is not None and t >= first_ms:
            ffmpeg.stdin.write(current)
            shown += 1
        if upcoming is None or (last_ms is not None and t >= last_ms):
            break
        t += 1000 / FPS
finally:
    ffmpeg.stdin.close()
    ffmpeg.wait()
for made in sorted(out.glob(f'{name}*')):
    print(made.name, made.stat().st_size)
print('frames shown', shown, 'size', W, H, 'kept', x0, x1, '->', width, height)
