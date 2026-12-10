"""`run.py`'s output as the repository's one results shape: `results/mapping.json`.

    python3 mapping/record.py <run.py's --out> [<another --out> …] > results/mapping.json

Several runs' outputs merge: an engine re-run on its own (RMLMapper, with a longer `--timeout`)
adds its runs and its equivalence to the first run's. Each run's command, commit and date is kept.

Per workload and size: each engine's medians over its repetitions (wall and CPU time, peak
memory, output size, and fossil's own `compile_ms` and `run_ms`) with, under `each`, the
time and memory of every repetition, or why it failed; and, where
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
    outs = [Path(p) for p in sys.argv[1:]]
    envs = [json.loads((out / "env.json").read_text()) for out in outs]
    env = envs[0]
    runs = [r for out in outs for r in csv.DictReader(open(out / "runs.csv"))]
    checks, seen = [], set()
    for out in outs:
        for c in csv.DictReader(open(out / "verify.csv")):
            key = (c["workload"], c["rows"], c["engine"])
            if key not in seen:
                seen.add(key)
                checks.append(c)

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
            timeouts = [float(r["wall_s"]) for r in rs if r["timed_out"] == "True"]
            if not ok:
                bad = rs[0]
                engines[engine] = {"failed": "timeout" if bad["timed_out"] == "True"
                                   else f"exit {bad['exit']}"}
                continue
            e = {"runs": len(ok)}
            if timeouts:
                e["timeouts_s"] = timeouts
            for field in ("wall_s", "cpu_s", "rss_mb", "tree_rss_mb", "out_bytes", "compile_ms",
                          "run_ms", "triples"):
                values = [number(r.get(field)) for r in ok]
                values = [v for v in values if v is not None]
                if values:
                    e[field] = statistics.median(values)
            # Every run, not only the median: a figure shows each repetition as a point.
            e["each"] = {field: [number(r.get(field)) for r in ok]
                         for field in ("wall_s", "cpu_s", "rss_mb", "tree_rss_mb")}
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
        "generated_by": " && ".join(e["command"] for e in envs),
        "commit": env["commit"],
        "dirty": any(e["dirty"] for e in envs),
        "date": env["date"],
        "runs_recorded": [{"command": e["command"], "commit": e["commit"], "dirty": e["dirty"],
                           "date": e["date"], "repeat": e["repeat"], "timeout_s": e["timeout_s"]}
                          for e in envs],
        "host": {"cpu": env["cpu"], "cores": env["cpus"], "memory_gib": env["memory_gb"],
                 "os": env["machine"]},
        "runs": env["repeat"],
        "timing": "median over the runs that exited 0, with the wall time of any that timed out; "
                  "wall and CPU time of the whole process tree; `each` lists every run that "
                  "exited 0, in order",
        "versions": {k: env[k] for k in ("fossil", "rmlmapper", "java", "java_xmx", "morph_kgc",
                                          "sdm_rdfizer", "python")},
        "workloads": list(workloads.values()),
    }, sys.stdout, indent=2, ensure_ascii=False)
    sys.stdout.write("\n")


if __name__ == "__main__":
    main()
