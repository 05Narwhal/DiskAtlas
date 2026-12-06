# F3: put the exFAT images the writer wrote into the check-win queue: the Windows reference copies (the references'
# own files kept in the expectation), wrapped mkfs.exfat images, and the crash-cut images after the documented replay
# (fsck.exfat -y on a copy, done by f3-replay.sh). Run with the scratch images made by the ignored tests of
# atlas-exfat (outside_images, outside_cuts) in X:\disk-atlas-testing\y4-f\f3.
import glob, json, os, shutil, subprocess, sys

B = r"X:\disk-atlas-testing"
F3 = os.environ.get("F3_DIR", B + r"\y4-f\f3")  # F3_DIR, F3_PREFIX: a later run of the same images (f3b-)
PFX = os.environ.get("F3_PREFIX", "f3")
q = B + r"\y4-queue"
WRAP = os.path.join(os.path.dirname(os.path.abspath(__file__)), "wrap-vhd.py")
os.makedirs(q, exist_ok=True)
# Read-only, hidden, archive and 2023-11-14 22:13:20 UTC, as the test's `try_mark` sets on lower.txt.
MARK = {"attributes": ["ReadOnly", "Hidden", "Archive"], "modified": (1700000000 + 11644473600) * 10000000}


def load(p):
    return json.load(open(p, encoding="utf-8-sig"))


def save(name, out):
    json.dump(out, open(rf"{q}\{name}.expect.json", "w", encoding="utf-8"), indent=1, ensure_ascii=False)
    print(name, len(out["files"]), "files")


def marked(files, under):
    for f in files:
        if f["path"] == under + "lower.txt":
            f.update(MARK)


for kind in ("4k", "128k"):
    name = f"f3-ref-exfat-{kind}"
    qname = name.replace("f3", PFX, 1)
    ref = load(rf"{B}\y4-bases\ref-exfat-{kind}.expect.json")
    ours = load(rf"{F3}\{name}.expect.json")
    marked(ours["files"], "atlas/")
    mine = {o["path"] for o in ours["files"]}
    keep = [f for f in ref["files"] if f["path"] not in mine]
    shutil.copyfile(rf"{F3}\{name}.vhd", rf"{q}\{qname}.vhd")
    save(qname, {"name": qname, "format": "exfat", "unit": "F3", "note": "a Windows-formatted reference written by atlas-exfat",
                "dirty": False, "files": keep + ours["files"], "absent": ref.get("absent", []) + ours["absent"]})


def wrap(src, name, note, ours):
    out = rf"{q}\{name}.vhd"
    if os.path.exists(out):
        os.remove(out)
    subprocess.run([sys.executable, "-I", WRAP, src, out, "--type", "exfat"], check=True)
    ours.update({"name": name, "format": "exfat", "unit": "F3", "note": note, "dirty": False})
    save(name, ours)


for kind in ("4k", "32k", "128k"):
    ours = load(rf"{F3}\f3-exfat-{kind}.expect.json")
    marked(ours["files"], "")
    wrap(rf"{F3}\f3-exfat-{kind}.img", f"{PFX}-mkfs-exfat-{kind}", "an mkfs.exfat image written by atlas-exfat", ours)

for img in [] if PFX != "f3" else sorted(glob.glob(rf"{F3}\cuts-replayed\cut-exfat-*-*.img")):
    base = os.path.basename(img)[:-4]
    ours = load(rf"{F3}\cuts\{base}.expect.json")
    wrap(img, "f3-" + base, "a crash cut of atlas-exfat after fsck.exfat -y (the documented replay)", ours)
