"""The N-Triples of a kept GTFS generation, for the suites that start from triples.

    python3 mapping/publish_nt.py --tools <dir> [--scale 1]

Morph-KGC runs the upstream mapping over `workloads/gtfs/data/<scale>/` and the result is made
canonical (one space before the dot, a plain string as a simple literal), sorted bytewise and
deduplicated, into `workloads/gtfs/data/<scale>.nt.gz`. Beside it,
`<scale>.nt.gz.json` names the engine and version that wrote it, the triple count and the
SHA-256 of the uncompressed text; `summarise.py` copies that into `results/mapping.json`.
Morph-KGC because it is the fastest of the processors whose triples are the same as fossil's,
value for value (`README.md`), and it writes standard N-Triples.
"""

import argparse
import gzip
import hashlib
import json
import subprocess
from pathlib import Path

import run


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--tools", type=Path, required=True)
    ap.add_argument("--scale", type=int, default=1)
    ap.add_argument("--work", type=Path, default=run.BENCH / ".work")
    a = ap.parse_args()
    a.python = str(a.tools / "venv/bin/python")
    a.seed = 0

    kept = run.ROOT / "workloads/gtfs/data" / str(a.scale)
    if not kept.is_dir():
        raise SystemExit(f"no kept generation at {kept}: generate one and keep it first")
    w = run.WORKLOADS["gtfs"]
    where = run.lay_out(w, a.scale, a)
    (where / "out").mkdir(exist_ok=True)
    subprocess.run([a.python, "-m", "morph_kgc", "morph.ini"], cwd=where, check=True)

    # `run.triples` spells a simple literal as `xsd:string`, to compare; canonical N-Triples
    # (RDF 1.1 §7) spells it simple, so that is undone.
    simple = run.XSD_STRING + " ."
    lines = sorted({l[:-len(simple) - 2] + " ." if l.endswith(simple) else l
                    for l in run.triples(where / "out/morph-kgc.nt")}, key=lambda l: l.encode())
    text = "".join(l + "\n" for l in lines).encode()
    target = kept.with_name(f"{a.scale}.nt.gz")
    with open(target, "wb") as raw, gzip.GzipFile(fileobj=raw, mode="wb", mtime=0) as gz:
        gz.write(text)
    version = subprocess.run(
        [a.python, "-c", "import importlib.metadata as m; print(m.version('morph-kgc'))"],
        capture_output=True, text=True, check=True).stdout.strip()
    meta = {"path": str(target.relative_to(run.ROOT)), "engine": "morph-kgc",
            "version": version, "triples": len(lines),
            "sha256": hashlib.sha256(text).hexdigest()}
    target.with_name(target.name + ".json").write_text(json.dumps(meta, indent=2) + "\n")
    print(json.dumps(meta))


if __name__ == "__main__":
    main()
