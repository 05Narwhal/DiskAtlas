# X7 item 4, step 1: reads a raw BGRA strip from tear.ps1 and reports
#  - torn frames: a grabbed frame whose moving rows split into rows equal to the previous grab and rows
#    equal to the next grab (two pictures in one composed frame), with the row where it splits;
#  - the cadence: how many grabs (vblanks at 60 Hz) each distinct picture stayed up.
# Usage: python -I tear.py <raw> <width> <height>
import sys
import numpy as np

raw, w, h = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
data = np.fromfile(raw, dtype=np.uint8)
n = data.size // (w * h * 4)
f = data[: n * w * h * 4].reshape(n, h, w, 4)[..., :3].astype(np.int16)
# Mean absolute difference per row between consecutive grabs: d[i, r] = |f[i+1, r] - f[i, r]|.
d = np.abs(f[1:] - f[:-1]).mean(axis=(2, 3))
SAME = 0.5          # a row this close is the same picture (raw capture of one texture: exact in practice)
MOVE = 2.0          # a row that differs by this much moved

torn = []
for i in range(1, n - 1):
    prev, nxt = d[i - 1], d[i]
    moving = (prev > MOVE) | (nxt > MOVE)
    as_prev = moving & (prev < SAME)            # this row did not change since the last grab
    as_next = moving & (nxt < SAME)             # this row does not change until the next grab
    a, b = int(as_prev.sum()), int(as_next.sum())
    if a >= 8 and b >= 8:
        rows_prev = np.nonzero(as_prev)[0]
        rows_next = np.nonzero(as_next)[0]
        torn.append((i, a, b, int(rows_prev.min()), int(rows_prev.max()), int(rows_next.min()), int(rows_next.max())))

changed = d.max(axis=1) > MOVE                  # grab i+1 shows a new picture
runs, run = [], 1
for c in changed:
    if c:
        runs.append(run)
        run = 1
    else:
        run += 1
runs = runs[1:]                                  # the first run started before the grab
hist = {k: runs.count(k) for k in sorted(set(runs))}
moving_rows = int((d.max(axis=0) > MOVE).sum())
print(f"{raw}: grabs={n} ({n / 60:.1f} s at 60/s) moving_rows={moving_rows}/{h} pictures={len(runs)} "
      f"({len(runs) / max(n / 60, 1e-9):.1f}/s) vblanks_per_picture={hist}")
print(f"torn grabs: {len(torn)}")
for t in torn[:12]:
    print("  grab {}: {} rows as the grab before (rows {}-{}), {} rows as the grab after (rows {}-{})".format(
        t[0], t[1], t[3], t[4], t[2], t[5], t[6]))
