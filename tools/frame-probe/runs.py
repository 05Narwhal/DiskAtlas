# X7 item 4: the vblanks each picture of a tear.ps1 strip stayed up, in order, one digit each (9 = 9 or more).
# Usage: python -I runs.py <raw> <width> <height>
import sys, numpy as np
raw, w, h = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
d = np.fromfile(raw, dtype=np.uint8); n = d.size // (w*h*4)
f = d[: n*w*h*4].reshape(n, h, w, 4)[..., :3].astype(np.int16)
diff = np.abs(f[1:] - f[:-1]).mean(axis=(1,2,3))
new = [0] + [i+1 for i, x in enumerate(diff) if x > 0.3]
runs = np.diff(new)
print(''.join(str(min(r,9)) for r in runs))
