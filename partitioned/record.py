"""results/partitioned.json from the runs' JSON lines (one per run, as web/run.mjs prints them).

    python3 partitioned/record.py runs.jsonl [more.jsonl ...] > results/partitioned.json
"""
import json, os, platform, subprocess, sys, datetime

def sh(*a):
    return subprocess.run(a, capture_output=True, text=True, cwd=os.path.dirname(__file__) or ".").stdout.strip()

runs = [json.loads(l) for f in sys.argv[1:] for l in open(f) if l.startswith("{")]
if os.path.exists("/proc/meminfo"):
    cpu = next(l.split(":", 1)[1].strip() for l in open("/proc/cpuinfo") if l.startswith("model name"))
    mem = int(next(l.split()[1] for l in open("/proc/meminfo") if l.startswith("MemTotal"))) / 2**20
else:  # macOS
    cpu, mem = sh("sysctl", "-n", "machdep.cpu.brand_string"), int(sh("sysctl", "-n", "hw.memsize")) / 2**30
# A run is of the graphar the lock names unless its line says otherwise (`"graphar": <rev>`),
# which is how runs of an earlier pin stay in the same file.
lock = open(os.path.join(os.path.dirname(__file__), "Cargo.lock")).read()
pinned = next(l.split("#")[1].strip('"') for l in lock.splitlines() if "graphar" in l and "#" in l and l.startswith("source"))
workloads = []
for r in runs:
    p = r["p"]
    workloads.append({
        # A LUBM run's scale is its universities (workloads/lubm-uba); a generated one's, its edges.
        "workload": "lubm-uba" if p.get("universities") else "generated",
        "scale": p.get("universities") or p["m"], "triples": r.get("edges"),
        "graphar": f"Kanzo-Tech/graphar@{r.get('graphar', pinned)}", "plan": r.get("plan"), "variant": r.get("variant", ""),
        "vertices": r.get("vertices"), "edges": r.get("edges"), "dropped": r.get("dropped"),
        "print": r.get("print"), "workers": r["workers"], "k": r["k"], "lz4": p.get("lz4", False),
        "delta_keys": p.get("delta_keys", False), "graph_discarded": r.get("graph_discarded", False),
        "seconds": r["seconds"], "phases_seconds": r["phases"],
        "spilled_mib": r["spilled_mb"], "written_mib": r["written_mb"], "opfs_peak_mib": r["opfs_peak_mb"],
        "wasm_mib_per_worker": r["wasm_mb_per_worker"], "opfs_quota_gib": r.get("quota_gb"),
    })
json.dump({
    "suite": "partitioned",
    "generated_by": "python3 partitioned/record.py " + " ".join(os.path.basename(a) for a in sys.argv[1:]),
    "commit": sh("git", "rev-parse", "HEAD"),
    "dirty": bool(sh("git", "status", "--porcelain", ".")),
    "date": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "host": {"cpu": cpu, "cores": os.cpu_count(), "memory_gib": round(mem, 1), "os": f"{platform.system()} {platform.release()}"},
    "runs": 1,
    "timing": "one run per row; wall time of the coordinator from its first stage to the commit, and of each stage",
    "versions": {"chromium": os.environ.get("CHROMIUM", ""),
                 "arrow": "arrow-rs 60 (IPC, LZ4_FRAME)", "parquet": "parquet 60 (Rust)"},
    "workloads": workloads,
}, sys.stdout, indent=2)
print()
