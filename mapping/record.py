"""`run.py`'s output as the repository's one results shape: `results/mapping.json`.

    python3 mapping/record.py <run.py's --out> > results/mapping.json

Per workload and size: each engine's medians over its repetitions (wall and CPU time, peak
memory, output size, and fossil's own `compile_ms` and `run_ms`), or why it failed; and, where
`run.py` checked it, whether each processor's triples equal fossil's, as RDF terms and as values,
with the triples only one side wrote counted per predicate and one example of each.
"""

import csv
import json
import statistics
import sys
from pathlib import Path


def number(v):
    try:
        f = float(v)
    except (TypeError, ValueError):
        return None
    return int(f) if f.is_integer() else f


def main():
    out = Path(sys.argv[1])
    env = json.loads((out / "env.json").read_text())
    runs = list(csv.DictReader(open(out / "runs.csv")))
    checks = list(csv.DictReader(open(out / "verify.csv")))

    workloads = {}
    for r in runs:
        key = (r["workload"], int(r["rows"]))
        w = workloads.setdefault(key, {"workload": r["workload"], "size": int(r["rows"]),
                                       "input_bytes": int(r["input_bytes"]), "engines": {}})
        w["engines"].setdefault(r["engine"], []).append(r)

    for (name, size), w in workloads.items():
        engines = {}
        for engine, rs in w["engines"].items():
            ok = [r for r in rs if r["exit"] == "0"]
            if not ok:
                bad = rs[0]
                engines[engine] = {"failed": "timeout" if bad["timed_out"] == "True"
                                   else f"exit {bad['exit']}"}
                continue
            e = {"runs": len(ok)}
            for field in ("wall_s", "cpu_s", "rss_mb", "tree_rss_mb", "out_bytes", "compile_ms",
                          "run_ms", "triples"):
                values = [number(r.get(field)) for r in ok]
                values = [v for v in values if v is not None]
                if values:
                    e[field] = statistics.median(values)
            engines[engine] = e
        w["engines"] = engines
        eq = {}
        for c in checks:
            if (c["workload"], int(c["rows"])) != (name, size):
                continue
            if c["engine"] == "fossil":
                w["triples"] = int(c["triples"])
                continue
            eq[c["engine"]] = {
                "triples": int(c["triples"]),
                "same_terms": c["same_terms"] == "True",
                "same_values": c["same_values"] == "True",
                "only_fossil": int(c["only_fossil"]),
                "only_engine": int(c["only_engine"]),
                "by_predicate": json.loads(c["by_predicate"] or "{}"),
            }
        if eq:
            w["equivalence"] = eq

    json.dump({
        "suite": "mapping",
        "generated_by": env["command"],
        "commit": env["commit"],
        "dirty": env["dirty"],
        "date": env["date"],
        "host": {"cpu": env["cpu"], "cores": env["cpus"], "memory_gib": env["memory_gb"],
                 "os": env["machine"]},
        "runs": env["repeat"],
        "timing": "median over the runs that exited 0; wall and CPU time of the whole process tree",
        "versions": {k: env[k] for k in ("fossil", "rmlmapper", "java", "java_xmx", "morph_kgc",
                                          "sdm_rdfizer", "python")},
        "workloads": list(workloads.values()),
    }, sys.stdout, indent=2, ensure_ascii=False)
    sys.stdout.write("\n")


if __name__ == "__main__":
    main()
