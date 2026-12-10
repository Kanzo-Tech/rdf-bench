"""The round trip of an RDF graph through GraphAr and its generated RML mapping, over a corpus.

    python3 -I roundtrip/run.py [--scales 1,10,60] [--pg DSN] [--rmlmapper JAR] [--out DIR]
                                [--results FILE]

For each graph of the corpus: write it with graphar-rdf, typed by its closed shapes (`src/main.rs`),
read it back with the reference reader, `@kanzo-tech/graphar/rdf` over DuckDB in Node
(`reader/read.mjs`), and run the graph's mapping.ttl (RML-Core) through Morph-KGC on DuckDB and on
PostgreSQL and through RMLMapper on PostgreSQL, with graphar's `conformance/rml/run.py` at the rev
`Cargo.toml` pins, vendored unchanged as `rml/run.py` (its SHA-256 is checked below). Each output is
compared with the input graph twice, with rdflib's `to_isomorphic`/`graph_diff` (run.py's `compare`):

- `as_written`: only RDF 1.1's identity of a simple literal with its xsd:string twin applied;
- `canonical`: run.py's `canon` applied to both sides, which also writes an integer or boolean
  literal in its canonical lexical form, the form graphar-rdf stores it in.

The proposition holds for a graph and a run when `canonical` is isomorphic (or every difference is
a processor defect run.py explains). Writes results/roundtrip.json, or `--results`.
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
RUN_PY_SHA256 = "f49d1b053b4401b438440018f822aaca9fe1a2e4b93871c24edc8bb80294a54f"
# graphar v0.1.0-alpha.4, the release the paper describes.
GRAPHAR_REV = "8b196008ef640d278612aec447d9f516469e8747"
GRAPHAR_TAG = "v0.1.0-alpha.4"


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
    """The triples of `path` as a set, with RDF 1.1's identity of simple literals applied."""
    g = Graph()
    g.parse(str(path), format=fmt or ("nt" if str(path).endswith(".nt") else "turtle"))
    if any(isinstance(x, BNode) for t in g for x in t):
        sys.exit(f"{path}: has blank nodes, which this comparison does not expect")
    out = set()
    for chunk in chunks(g):
        out |= set(rdf11(chunk))
    return out


def chunks(triples, n=100_000):
    batch = []
    for t in triples:
        batch.append(t)
        if len(batch) == n:
            yield batch
            batch = []
    if batch:
        yield batch


def canonical(triples):
    """run.py's `canon`, applied a chunk at a time so that no graph of a million triples is held."""
    out = set()
    for chunk in chunks(triples):
        out |= set(rml.canon(chunk))
    return out


# run.py's runners parse each output through its module-level `parse`; this keeps the triples as
# written beside the canonical ones, and the seconds spent parsing, which are not the processor's.
CAPTURED = {}


def capturing_parse(path, fmt=None):
    start = time.perf_counter()
    CAPTURED["raw"] = read_raw(path, fmt)
    out = canonical(CAPTURED["raw"])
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


# Up to this many triples, the comparison is also run.py's `compare` (rdflib's `to_isomorphic` and
# `graph_diff`), and the two must agree; above it, rdflib's graphs do not fit beside each other.
ISOMORPHIC_UP_TO = 200_000


def to_graph(triples):
    g = Graph()
    for t in triples:
        g.add(t)
    return g


def diff(expected, got):
    """With no blank node on either side (read_raw refuses one), two graphs are isomorphic exactly
    when their sets of triples are equal; the differences are explained as run.py's `compare`
    explains them, with its `defect`."""
    missing, extra = expected - got, got - expected
    out = {"isomorphic": not missing and not extra}
    if len(expected) <= ISOMORPHIC_UP_TO and len(got) <= ISOMORPHIC_UP_TO:
        r = rml.compare(to_graph(expected), to_graph(got))
        assert r["equal"] == out["isomorphic"], "set equality and rdflib's isomorphism disagree"
        out["rdflib_to_isomorphic"] = r["equal"]
    if out["isomorphic"]:
        return out
    explained, unmatched = {}, list(extra)
    for want in missing:
        twin = next(((g, d) for g in unmatched if (d := rml.defect(want, g))), None)
        if twin is None:
            explained = None
            break
        unmatched.remove(twin[0])
        explained[twin[1]] = explained.get(twin[1], 0) + 1
    show = lambda ts: sorted(" ".join(x.n3() for x in t) for t in ts)[:8]
    out.update({"explained": explained is not None and not unmatched, "defects": explained or {},
                "missing_count": len(missing), "extra_count": len(extra),
                "missing": show(missing), "extra": show(extra)})
    return out


def run_one(item, out, args, writer):
    name = item["workload"] + (f"-{item['scale']}" if "scale" in item else "")
    work = out / name
    w = subprocess.run([str(writer), str(item["shapes"]), str(item["data"]), str(work)],
                       capture_output=True, text=True)
    entry = {k: (str(v.relative_to(REPO) if v.is_relative_to(REPO) else v) if isinstance(v, Path) else v)
             for k, v in item.items()}
    if w.returncode != 0:
        entry["error"] = "graphar-rdf write: " + rml.tail(w.stdout + w.stderr)
        return entry
    written = json.loads(w.stdout)
    graph = work / "graph"
    raw_expected = read_raw(item["data"])
    expected = canonical(raw_expected)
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

        def reference():
            """`@kanzo-tech/graphar/rdf`: every triple, `rdf(graph).match()`'s SQL on DuckDB."""
            nt = tmp / "graphar-rdf.nt"
            r = subprocess.run(["node", str(HERE / "reader" / "read.mjs"), str(graph), str(nt)],
                               capture_output=True, text=True)
            if r.returncode != 0:
                raise RuntimeError(rml.tail(r.stdout + r.stderr))
            CAPTURED["seconds"] = json.loads(r.stdout.strip().splitlines()[-1])["seconds"]
            return rml.parse(nt, "nt")

        runs = {"@kanzo-tech/graphar/rdf": reference}
        runs["morph-kgc/duckdb/rml"] = lambda: rml.morph(graph, tmp, f"duckdb:///{db}", "morph-duckdb")
        if pgdb:
            p = dict(kv.split("=", 1) for kv in args.pg.split())
            url = (f"postgresql+psycopg2://{p.get('user', 'postgres')}:{p.get('password', '')}"
                   f"@{p.get('host', '127.0.0.1')}:{p.get('port', '5432')}/{pgdb}")
            runs["morph-kgc/postgresql/rml"] = lambda: rml.morph(graph, tmp, url, "morph-pg")
            if args.rmlmapper:
                runs["rmlmapper/postgresql/rml"] = lambda: rml.rmlmapper(graph, tmp, args.rmlmapper, args.pg, pgdb)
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
    """The host: from /proc on Linux, from sysctl elsewhere (macOS)."""
    if Path("/proc/meminfo").exists():
        cpu = next((l.split(":", 1)[1].strip() for l in Path("/proc/cpuinfo").read_text().splitlines()
                    if l.startswith("model name")), platform.processor())
        mem = next(int(l.split()[1]) for l in Path("/proc/meminfo").read_text().splitlines() if l.startswith("MemTotal")) * 1024
    else:
        sysctl = lambda k: subprocess.run(["sysctl", "-n", k], capture_output=True, text=True).stdout.strip()
        cpu, mem = sysctl("machdep.cpu.brand_string"), int(sysctl("hw.memsize"))
    return {"cpu": cpu, "cores": os.cpu_count(), "memory_gib": round(mem / 2**30, 1),
            "os": f"{platform.system()} {platform.release()}"}


def versions(args):
    from importlib.metadata import version
    reader = lambda p: json.loads((HERE / "reader" / "node_modules" / p / "package.json").read_text())["version"]
    v = {"graphar-rdf": f"Kanzo-Tech/graphar {GRAPHAR_TAG} ({GRAPHAR_REV}, Cargo.lock)",
         "@kanzo-tech/graphar": reader("@kanzo-tech/graphar"),
         "@duckdb/node-api": reader("@duckdb/node-api"),
         "node": subprocess.run(["node", "--version"], capture_output=True, text=True).stdout.strip(),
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


def generated_by(argv):
    """The command line, without a password, and without the paths (`--out`, `--results`)."""
    out, skip = [], False
    for a in argv:
        if skip:
            skip = False
        elif a in ("--out", "--results"):
            skip = True
        elif not a.startswith(("--out=", "--results=")):
            out.append(" ".join(x for x in a.split() if not x.startswith("password=")))
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--scales", default="1,10,60")
    ap.add_argument("--pg", help="libpq DSN without dbname, e.g. 'host=127.0.0.1 port=5432 user=postgres password=postgres'")
    ap.add_argument("--rmlmapper", help="the RMLMapper jar")
    ap.add_argument("--out", type=Path, default=HERE / "out", help="where the graphs are written")
    ap.add_argument("--results", type=Path, default=REPO / "results" / "roundtrip.json")
    args = ap.parse_args()
    scales = [int(s) for s in args.scales.split(",") if s]
    subprocess.run(["cargo", "build", "--release", "--quiet"], cwd=HERE, check=True)
    writer = HERE / "target" / "release" / "roundtrip"
    entries = [run_one(item, args.out, args, writer) for item in corpus(scales, args.out)]
    result = {
        "suite": "roundtrip",
        "generated_by": "python3 -I roundtrip/run.py " + " ".join(generated_by(sys.argv[1:])),
        "commit": git("rev-parse", "HEAD"),
        "dirty": bool(git("status", "--porcelain", "--untracked-files=no")),
        "date": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "host": host(),
        "runs": 1,
        "timing": "one run; a processor's seconds are its wall time, without rdflib's parse of its output "
                  "(@kanzo-tech/graphar/rdf: attach, mapping and the query with its rows, without the N-Triples written); write_seconds is graphar-rdf's write in "
                  "process; load_seconds loads the tables into each database",
        "versions": versions(args),
        "workloads": entries,
    }
    args.results.parent.mkdir(parents=True, exist_ok=True)
    args.results.write_text(json.dumps(result, indent=1, ensure_ascii=False) + "\n")
    bad = [(e["workload"], e.get("scale"), n) for e in entries for n, r in e.get("runs", {}).items()
           if not r.get("round_trip")] + [(e["workload"], e.get("scale"), "write") for e in entries if "error" in e]
    print(json.dumps({"not_round_tripped": bad}), file=sys.stderr)


if __name__ == "__main__":
    main()
