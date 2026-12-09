"""The round trip of an RDF graph through GraphAr and its generated RML mapping, over a corpus.

    python3 -I roundtrip/run.py [--scales 1,10,60] [--pg DSN] [--rmlmapper JAR] [--out DIR]

For each graph of the corpus: write it with graphar-rdf, typed by its closed shapes (`src/main.rs`,
which also reads it back through graphar-rdf's own reader), then run the graph's mapping.ttl
(RML-Core) and mapping.r2rml.ttl (R2RML) through Morph-KGC on DuckDB and on PostgreSQL and through
RMLMapper on PostgreSQL, with graphar's `conformance/rml/run.py` at the rev `Cargo.toml` pins,
vendored unchanged as `rml/run.py` (its SHA-256 is checked below). Each output is compared with the
input graph twice, with rdflib's `to_isomorphic`/`graph_diff` (run.py's `compare`):

- `as_written`: only RDF 1.1's identity of a simple literal with its xsd:string twin applied;
- `canonical`: run.py's `canon` applied to both sides, which also writes an integer or boolean
  literal in its canonical lexical form, the form graphar-rdf stores it in.

The proposition holds for a graph and a run when `canonical` is isomorphic (or every difference is
a processor defect run.py explains). Writes results/roundtrip.json.
"""

import argparse
import datetime
import hashlib
import importlib.util
import json
import os
import platform
import subprocess
import sys
import tempfile
import time
import warnings
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent
RUN_PY_SHA256 = "717cc6a208ed01a7edca045d3051d5cb07143792936b12c31f1b85fe58034d38"
GRAPHAR_REV = "a78f514be23b90cc3b0354bfbc4cfcb20130f981"


def load_rml():
    path = HERE / "rml" / "run.py"
    digest = hashlib.sha256(path.read_bytes()).hexdigest()
    if digest != RUN_PY_SHA256:
        sys.exit(f"rml/run.py is not graphar@{GRAPHAR_REV}'s conformance/rml/run.py ({digest})")
    spec = importlib.util.spec_from_file_location("rml_run", path)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


rml = load_rml()
# rdflib warns of every boolean it cannot map (RMLMapper's "t"/"f", F5): data, kept as written.
warnings.filterwarnings("ignore", message="Parsing weird boolean")
from rdflib import BNode, Graph, Literal  # noqa: E402  (after run.py set rdflib's flags)


def rdf11(g):
    """A simple literal as its xsd:string twin, which RDF 1.1 says it is; nothing else."""
    out = Graph()
    for s, p, o in g:
        if isinstance(o, Literal) and o.datatype is None and o.language is None:
            o = Literal(str(o), datatype=rml.XS)
        out.add((s, p, o))
    return out


def read_raw(path, fmt=None):
    g = Graph()
    g.parse(str(path), format=fmt or ("nt" if str(path).endswith(".nt") else "turtle"))
    if any(isinstance(x, BNode) for t in g for x in t):
        sys.exit(f"{path}: has blank nodes, which this comparison does not expect")
    return rdf11(g)


# run.py's runners parse each output through its module-level `parse`; this keeps the graph as
# written beside the canonical one, and the seconds spent parsing, which are not the processor's.
CAPTURED = {}
_parse = rml.parse


def capturing_parse(path, fmt=None):
    start = time.perf_counter()
    CAPTURED["raw"] = read_raw(path, fmt)
    out = rml.canon(CAPTURED["raw"])
    CAPTURED["parse_seconds"] = time.perf_counter() - start
    return out


rml.parse = capturing_parse


def corpus(scales, out):
    c = HERE / "corpus"
    items = [
        {"workload": "quijote", "shapes": c / "quijote.shex", "data": c / "quijote.ttl",
         "note": "the paper's running example; must round-trip exactly"},
        {"workload": "quijote-050", "shapes": c / "quijote.shex", "data": c / "quijote-050.ttl",
         "note": "the running example with ex:age \"050\"^^xsd:integer: equal only up to canonical forms"},
        {"workload": "people-shex", "shapes": c / "people.shex", "data": c / "people.ttl",
         "note": f"graphar-rdf's test fixture (crates/graphar-rdf/tests/data@{GRAPHAR_REV[:7]}), ShEx"},
        {"workload": "people-shacl", "shapes": c / "people.shacl.ttl", "data": c / "people.ttl",
         "note": f"graphar-rdf's test fixture (crates/graphar-rdf/tests/data@{GRAPHAR_REV[:7]}), SHACL"},
    ]
    for s in scales:
        d = out / f"lubm-{s}" / "input"
        if not (d / "data.nt").exists():
            subprocess.run(["cargo", "run", "--release", "--quiet", "--", str(s), str(d)],
                           cwd=REPO / "workloads" / "lubm", check=True)
        items.append({"workload": "lubm", "scale": s, "shapes": d / "shapes.ttl", "data": d / "data.nt",
                      "note": "workloads/lubm, SHACL"})
    return items


def diff(expected, got):
    r = rml.compare(expected, got)
    return {"isomorphic": r["equal"], **{k: r[k] for k in ("explained", "defects", "missing", "extra") if k in r}}


def run_one(item, out, args, writer):
    name = item["workload"] + (f"-{item['scale']}" if "scale" in item else "")
    work = out / name
    w = subprocess.run([str(writer), str(item["shapes"]), str(item["data"]), str(work)],
                       capture_output=True, text=True)
    entry = {k: (str(v.relative_to(REPO)) if isinstance(v, Path) else v) for k, v in item.items()}
    if w.returncode != 0:
        entry["error"] = "graphar-rdf write: " + rml.tail(w.stdout + w.stderr)
        return entry
    written = json.loads(w.stdout)
    graph = work / "graph"
    raw_expected = read_raw(item["data"])
    expected = rml.canon(raw_expected)
    entry.update({"triples": len(raw_expected), "triples_written": written["written"],
                  "write_seconds": written["write_seconds"],
                  "vertices": written["vertices"], "edges": written["edges"], "runs": {}})
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        db = tmp / "graph.duckdb"
        t = time.perf_counter()
        con = rml.load_duckdb(graph, db)
        entry["load_seconds"] = {"duckdb": time.perf_counter() - t}
        pgdb = None
        if args.pg:
            t = time.perf_counter()
            pgdb = rml.load_pg(con, args.pg)
            entry["load_seconds"]["postgresql"] = time.perf_counter() - t
        con.close()

        def graphar_rdf():
            CAPTURED["seconds"] = written["read_seconds"]
            return rml.parse(work / "graphar-rdf.nt", "nt")

        runs = {"graphar-rdf/read": graphar_rdf}
        runs["morph-kgc/duckdb/rml"] = lambda: rml.morph(graph, tmp, f"duckdb:///{db}", "morph-duckdb")
        runs["morph-kgc/duckdb/r2rml"] = lambda: rml.morph(graph, tmp, f"duckdb:///{db}", "morph-duckdb-r2rml", True)
        if pgdb:
            p = dict(kv.split("=", 1) for kv in args.pg.split())
            url = (f"postgresql+psycopg2://{p.get('user', 'postgres')}:{p.get('password', '')}"
                   f"@{p.get('host', '127.0.0.1')}:{p.get('port', '5432')}/{pgdb}")
            runs["morph-kgc/postgresql/rml"] = lambda: rml.morph(graph, tmp, url, "morph-pg")
            runs["morph-kgc/postgresql/r2rml"] = lambda: rml.morph(graph, tmp, url, "morph-pg-r2rml", True)
            if args.rmlmapper:
                runs["rmlmapper/postgresql/rml"] = lambda: rml.rmlmapper(graph, tmp, args.rmlmapper, args.pg, pgdb)
                runs["rmlmapper/postgresql/r2rml"] = lambda: rml.rmlmapper_r2rml(
                    graph, tmp, args.rmlmapper, args.pg, pgdb)
        for run_name, run in runs.items():
            CAPTURED.clear()
            t = time.perf_counter()
            try:
                got = run()
            except Exception as e:  # noqa: BLE001 - every failure is a result to report
                entry["runs"][run_name] = {"error": str(e)[-800:], "seconds": time.perf_counter() - t}
                print(f"{name} {run_name}: FAILED", file=sys.stderr, flush=True)
                continue
            seconds = CAPTURED.pop("seconds", time.perf_counter() - t - CAPTURED["parse_seconds"])
            r = {"triples_read": len(got), "seconds": seconds,
                 "as_written": diff(raw_expected, CAPTURED["raw"]), "canonical": diff(expected, got)}
            c = r["canonical"]
            r["round_trip"] = c["isomorphic"] or bool(c.get("explained"))
            entry["runs"][run_name] = r
            print(f"{name} {run_name}: read {len(got)}, as written {r['as_written']['isomorphic']}, "
                  f"canonical {c['isomorphic']}{' (explained)' if c.get('explained') else ''}, {seconds:.2f} s",
                  file=sys.stderr, flush=True)
            del got
            CAPTURED.clear()
    return entry


def git(*a):
    return subprocess.run(["git", *a], cwd=REPO, capture_output=True, text=True).stdout.strip()


def host():
    cpu = next((l.split(":", 1)[1].strip() for l in Path("/proc/cpuinfo").read_text().splitlines()
                if l.startswith("model name")), platform.processor())
    mem = next(int(l.split()[1]) for l in Path("/proc/meminfo").read_text().splitlines() if l.startswith("MemTotal"))
    return {"cpu": cpu, "cores": os.cpu_count(), "memory_gib": round(mem / 2**20, 1),
            "os": f"{platform.system()} {platform.release()}"}


def versions(args):
    from importlib.metadata import version
    v = {"graphar-rdf": f"Kanzo-Tech/graphar@{GRAPHAR_REV} (Cargo.lock)",
         "conformance/rml/run.py": f"Kanzo-Tech/graphar@{GRAPHAR_REV}, sha256 {RUN_PY_SHA256}",
         "python": platform.python_version()}
    for p in ("morph-kgc", "rdflib", "duckdb", "duckdb-engine", "psycopg2-binary", "SQLAlchemy", "pandas"):
        v[p] = version(p)
    if args.pg:
        import psycopg2
        c = psycopg2.connect(args.pg + " dbname=postgres")
        cur = c.cursor()
        cur.execute("SHOW server_version")
        v["postgresql"] = cur.fetchone()[0]
        c.close()
    if args.rmlmapper:
        v["rmlmapper"] = Path(args.rmlmapper).name
        j = subprocess.run(["java", "-version"], capture_output=True, text=True).stderr
        v["java"] = next(l for l in j.splitlines() if "version" in l)
    return v


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--scales", default="1,10,60")
    ap.add_argument("--pg", help="libpq DSN without dbname, e.g. 'host=127.0.0.1 port=5432 user=postgres password=postgres'")
    ap.add_argument("--rmlmapper", help="the RMLMapper jar")
    ap.add_argument("--out", type=Path, default=HERE / "out")
    args = ap.parse_args()
    scales = [int(s) for s in args.scales.split(",") if s]
    subprocess.run(["cargo", "build", "--release", "--quiet"], cwd=HERE, check=True)
    writer = HERE / "target" / "release" / "roundtrip"
    entries = [run_one(item, args.out, args, writer) for item in corpus(scales, args.out)]
    result = {
        "suite": "roundtrip",
        "generated_by": "python3 -I roundtrip/run.py " + " ".join(
            a if "password=" not in a else " ".join(x for x in a.split() if not x.startswith("password="))
            for a in sys.argv[1:]),
        "commit": git("rev-parse", "HEAD"),
        "dirty": bool(git("status", "--porcelain", "--untracked-files=no")),
        "date": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "host": host(),
        "runs": 1,
        "timing": "one run; a processor's seconds are its wall time, without rdflib's parse of its output "
                  "(graphar-rdf/read: the in-process read alone); write_seconds is graphar-rdf's write in "
                  "process; load_seconds loads the tables into each database",
        "versions": versions(args),
        "workloads": entries,
    }
    (REPO / "results").mkdir(exist_ok=True)
    (REPO / "results" / "roundtrip.json").write_text(json.dumps(result, indent=1, ensure_ascii=False) + "\n")
    bad = [(e["workload"], e.get("scale"), n) for e in entries for n, r in e.get("runs", {}).items()
           if not r.get("round_trip")] + [(e["workload"], e.get("scale"), "write") for e in entries if "error" in e]
    print(json.dumps({"not_round_tripped": bad}), file=sys.stderr)


if __name__ == "__main__":
    main()
