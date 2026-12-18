import re, sys
from PIL import Image, ImageDraw, ImageFont
D = sys.argv[1]; OUT = sys.argv[2]
FONT = "/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Regular.ttf"
FONTB = "/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Bold.ttf"
S = 2  # render scale
fs = 14 * S
f = ImageFont.truetype(FONT, fs); fb = ImageFont.truetype(FONTB, fs)
cw = f.getlength("M"); lh = int(fs * 1.45)
COLS, ROWS = 88, 19
PAD, BAR = 18 * S, 30 * S
W = int(PAD * 2 + cw * COLS); H = BAR + PAD + lh * ROWS + PAD
BG = (24, 24, 32); FG = (220, 222, 230); DIM = (120, 124, 140)
X256 = {173: (215, 135, 95), 72: (95, 175, 135), 105: (135, 135, 255), 180: (215, 175, 135), 109: (135, 175, 175), 244: (128, 128, 128)}
def parse(text):
    lines = []
    for raw in text.replace("\r", "").split("\n"):
        cells = []; st = {"b": 0, "d": 0, "c": None}
        for part in re.split(r"(\x1b\[[0-9;]*m)", raw):
            m = re.fullmatch(r"\x1b\[([0-9;]*)m", part)
            if m:
                codes = [int(x) for x in m.group(1).split(";") if x] or [0]
                i = 0
                while i < len(codes):
                    c = codes[i]
                    if c == 0: st = {"b": 0, "d": 0, "c": None}
                    elif c == 1: st["b"] = 1
                    elif c == 2: st["d"] = 1
                    elif c == 32: st["c"] = (120, 200, 120)
                    elif c == 33: st["c"] = (230, 190, 90)
                    elif c == 36: st["c"] = (110, 200, 220)
                    elif c == 38: st["c"] = X256.get(codes[i + 2], FG); i += 2
                    i += 1
                continue
            for ch in part:
                cells.append((ch, dict(st)))
        lines.append(cells)
    return lines
chrome = Image.new("RGB", (W, H), BG)
dr = ImageDraw.Draw(chrome)
dr.rectangle([0, 0, W, BAR], fill=(34, 34, 44))
for i, col in enumerate([(255, 95, 86), (255, 189, 46), (39, 201, 63)]):
    x = PAD + i * 20 * S; dr.ellipse([x, BAR / 2 - 6 * S, x + 12 * S, BAR / 2 + 6 * S], fill=col)
dr.text((W / 2, BAR / 2), "attic", font=ImageFont.truetype(FONT, 12 * S), fill=DIM, anchor="mm")
def frame(lines, cursor=None):
    im = chrome.copy(); d = ImageDraw.Draw(im)
    lines = lines[-ROWS:]
    for r, cells in enumerate(lines):
        y = BAR + PAD + r * lh
        for c, (ch, st) in enumerate(cells[:COLS]):
            if ch == " ": continue
            col = st["c"] or FG
            if st["d"]: col = DIM if not st["c"] else tuple(int(v * .6) for v in col)
            if st["c"] is None and st["b"]: col = (245, 245, 250)
            d.text((PAD + c * cw, y), ch, font=fb if st["b"] else f, fill=col)
    if cursor is not None:
        r, c = cursor; y = BAR + PAD + r * lh
        d.rectangle([PAD + c * cw, y + 2 * S, PAD + (c + 1) * cw - 2, y + fs + 4 * S], fill=(200, 200, 210))
    return im
frames = []
def add(im, ms):
    frames.append((im, ms))
PS = {"b": 1, "d": 0, "c": (110, 200, 220)}; PROMPT = [("$", PS), (" ", PS)]
scenes = [("attic search sqlite wal", "s1"), ("attic search \"~my app feels slow\" --limit 2", "s2"), ("attic secrets", "s3")]
for cmd, name in scenes:
    out = parse(open(f"{D}/{name}.ans", encoding="utf-8").read())
    while out and not out[-1]: out.pop()
    base = [[]]
    add(frame([PROMPT], (0, 2)), 600)
    plain = {"b": 0, "d": 0, "c": None}
    for i in range(1, len(cmd) + 1):
        line = PROMPT + [(ch, plain) for ch in cmd[:i]]
        add(frame([line], (0, 2 + i)), 45)
    add(frame([line], None), 350)
    full = [line] + out
    hold = 3800 if name == "s3" else 2600
    add(frame(full), hold)
add(frames[-1][0], 1500)
ims = [im.convert("P", palette=Image.ADAPTIVE, colors=64) for im, _ in frames]
ims[0].save(OUT, save_all=True, append_images=ims[1:], duration=[ms for _, ms in frames], loop=0, disposal=1)
frames[-2][0].save(OUT.replace(".gif", "-secrets.png"))
print(W // S, H // S, len(frames))
