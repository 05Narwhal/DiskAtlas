# F3: the relocation on Windows' own layout. Every file of the two Windows exFAT references is overwritten by the
# ignored test `outside_overwrites` (4 of the 32 entry sets of each reference have their primary in the last slot
# of a sector: f3-sets.py), then the images go to the check-win queue.
#   f3-reloc.py prep <dir>            copies ref-exfat-{4k,128k}.vhd to <dir>\reloc-exfat-*.vhd and lists their file paths
#   (run: ATLAS_EXFAT_OUTSIDE_DIR=<dir> cargo test --release --lib outside_overwrites -- --ignored)
#   f3-reloc.py expect <dir> <prefix> expect.json files from the test's .overwrites.tsv, images into the queue
import json, os, shutil, sys
B = r"X:\disk-atlas-testing"
mode, d = sys.argv[1], sys.argv[2]
for k in ("4k", "128k"):
    ref = rf"{B}\y4-bases\ref-exfat-{k}"
    img = rf"{d}\reloc-exfat-{k}"
    e = json.load(open(ref + ".expect.json", encoding="utf-8-sig"))
    if mode == "prep":
        shutil.copyfile(ref + ".vhd", img + ".vhd")
        os.chmod(img + ".vhd", 0o666)
        open(img + ".paths.txt", "w", encoding="utf-8").write("\n".join(f["path"] for f in e["files"] if f.get("size", 0) > 0) + "\n")
    else:
        name = f"{sys.argv[3]}-reloc-exfat-{k}"
        new = {}
        for line in open(img + ".overwrites.tsv", encoding="utf-8"):
            p, size, sha = line.rstrip("\n").split("\t")
            new[p] = (int(size), sha)
        for f in e["files"]:
            if f["path"] in new:
                f["size"], f["sha256"] = new[f["path"]]
                f.pop("modified", None)
        shutil.copyfile(img + ".vhd", rf"{B}\y4-queue\{name}.vhd")
        e.update({"name": name, "unit": "F3", "note": "every file of the Windows reference overwritten by atlas-exfat (sets across a sector relocated)", "dirty": False})
        json.dump(e, open(rf"{B}\y4-queue\{name}.expect.json", "w", encoding="utf-8"), indent=1, ensure_ascii=False)
        print(name, len(new), "files overwritten")
