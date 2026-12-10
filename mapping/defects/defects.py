"""When is a defect in a mapping reported? fossil against the RML processors, one defect at a time.

    mapping/.tools/venv/bin/python mapping/defects/defects.py --tools mapping/.tools

Run it with the Python `setup.sh` made, whose `pyrudof` is the validator.

Each case changes `base.fossil` and `base.rml.ttl` (GTFS-Madrid-Bench's agencies and routes, over
the kept scale-1 generation in `workloads/gtfs/data/1`) in the same way, to introduce one defect,
and runs fossil and every processor on it. A run is classed as:

- `compile`: fossil refused the program before reading any data, with the diagnostic it names;
- `run`: the engine exited with an error;
- `validation`: the engine exited cleanly, and only validating its output against `defects.shex`
  (rudof, through `pyrudof`, every subject of a class checked against the shape of that class)
  finds the defect;
- `silent`: the engine exited cleanly and its output conforms, so nothing reports the defect.

The base case must be `ok` for every engine (exit 0, output conforms), or the run fails rather than
writes. The defects are written by us, one per class: they say WHEN a class of defect is reported,
not how often such defects occur.
"""

import argparse
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
BENCH = HERE.parent
ROOT = BENCH.parent
sys.path.insert(0, str(BENCH))
sys.path.insert(0, str(BENCH / "engines"))
import run as harness  # noqa: E402

DATA = ROOT / "workloads/gtfs/data/1"
PROCESSORS = ["rmlmapper", "sdm-rdfizer", "morph-kgc"]


def edit(text, old, new):
    assert text.count(old) == 1, f"`{old}` is not in the base exactly once"
    return text.replace(old, new)


# name → (what it is, the fossil edit, the RML edit); each edit is (old, new) on the base text.
CASES = {
    "base": ("the correct mapping", None, None),
    "unknown-column": (
        "a column that does not exist (agency_nam for agency_name)",
        ("name     = AgencyRow.agency_name", "name     = AgencyRow.agency_nam"),
        ('rml:reference "agency_name"', 'rml:reference "agency_nam"'),
    ),
    "wrong-datatype": (
        "a value of the wrong datatype: the route type, a number, where the shape wants a string",
        ("longName = RouteRow.route_long_name", "longName = RouteRow.route_type"),
        ('rr:objectMap [ rml:reference "route_long_name" ]',
         'rr:objectMap [ rml:reference "route_type" ; rr:datatype xsd:integer ]'),
    ),
    "missing-required": (
        "a required property not written (an agency's name)",
        ("    name     = AgencyRow.agency_name\n", ""),
        ('  rr:predicateObjectMap [ rr:predicate foaf:name ; rr:objectMap [ rml:reference "agency_name" ] ] ;\n',
         ""),
    ),
    "edge-wrong-type": (
        "an edge to a vertex of the wrong type: a route's agency pointing at routes",
        ("agency   = Agency(RouteRow.agency_id)", "agency   = Route(RouteRow.agency_id)"),
        ("rr:objectMap [ rr:parentTriplesMap <#Agencies> ;", "rr:objectMap [ rr:parentTriplesMap <#Routes> ;"),
    ),
    "two-templates": (
        "two subject templates for one type: a second mapping of agencies under another IRI",
        ("Routes : Route from RouteRow",
         'MoreAgencies : Agency from AgencyRow\n'
         '    @subject = "http://transport.linkeddata.es/madrid/agencies/{AgencyRow.agency_id}"\n'
         '    type     = "http://vocab.gtfs.org/terms#Agency"\n'
         '    name     = AgencyRow.agency_name\n\n'
         'Routes : Route from RouteRow'),
        ("<#Routes> a rr:TriplesMap ;",
         '<#MoreAgencies> a rr:TriplesMap ;\n'
         '  rml:logicalSource [ rml:source "data/AGENCY.csv" ; rml:referenceFormulation ql:CSV ] ;\n'
         '  rr:subjectMap [ rr:template "http://transport.linkeddata.es/madrid/agencies/{agency_id}" ; '
         'rr:class gtfs:Agency ] ;\n'
         '  rr:predicateObjectMap [ rr:predicate foaf:name ; rr:objectMap [ rml:reference "agency_name" ] ] .\n\n'
         '<#Routes> a rr:TriplesMap ;'),
    ),
    "join-one-side": (
        "a join condition that names one side only: the agency joined on the route's own id",
        ("Routes : Route from RouteRow\n",
         "Routes : Route from RouteRow.join(AgencyRow, on = RouteRow.agency_id == RouteRow.route_id)\n"),
        ('rr:joinCondition [ rr:child "agency_id" ; rr:parent "agency_id" ]',
         'rr:joinCondition [ rr:child "agency_id" ; rr:parent "route_id" ]'),
    ),
}


class Case:
    """What `harness.engines` and `harness.configure` ask of a workload."""
    rml = "legacy"
    program = "program.fossil"

    def __init__(self, name):
        self.name = name


def validate(nt):
    """`nt` against `defects.shex`: every subject of a class against that class's shape. Answers
    (conforms, the first violations)."""
    import pyrudof

    rudof = pyrudof.Rudof(pyrudof.RudofConfig())
    rudof.read_data(str(nt), format=pyrudof.RDFFormat.NTriples)
    rudof.read_shex(str(HERE / "defects.shex"))
    rudof.read_shapemap(
        "{FOCUS <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://vocab.gtfs.org/terms#Agency>}"
        "@<http://vocab.gtfs.org/terms#Agency>,"
        "{FOCUS <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://vocab.gtfs.org/terms#Route>}"
        "@<http://vocab.gtfs.org/terms#Route>")
    report = rudof.validate_shex()
    bad = [f"{v.node} @ {v.shape}: {str(v.details)[:200]}" for v in report.violations][:3]
    return report.conforms, bad


def first_error(text):
    lines = [l.strip() for l in text.splitlines() if l.strip() and "JAVA_TOOL_OPTIONS" not in l]
    errors = [l for l in lines if "warning" not in l.lower()
              and any(w in l.lower() for w in ("error", "exception", "not found", "does not",
                                               "invalid", "missing"))]
    # A traceback ends with the error it raised; a log names it on its last error line.
    return (errors or lines or [""])[-1][:300]


def triples_in(path):
    try:
        with open(path, encoding="utf-8") as f:
            return sum(1 for l in f if l.strip())
    except OSError:
        return 0


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--tools", type=Path, required=True)
    ap.add_argument("--fossil", type=Path, default=BENCH / "driver/target/release/fossil-bench")
    ap.add_argument("--rmlmapper", default="rmlmapper-8.1.0-r380-all.jar")
    ap.add_argument("--xmx", default="8g")
    ap.add_argument("--timeout", type=float, default=600)
    ap.add_argument("--work", type=Path, default=BENCH / ".work/defects")
    ap.add_argument("--out", type=Path, default=ROOT / "results/defects.json")
    a = ap.parse_args()
    a.tools, a.fossil, a.work = a.tools.resolve(), a.fossil.resolve(), a.work.resolve()
    a.python = str(a.tools / "venv/bin/python")
    a.repeat, a.seed = 1, 0

    program = (HERE / "base.fossil").read_text(encoding="utf-8")
    mapping = (HERE / "base.rml.ttl").read_text(encoding="utf-8")
    cases = []
    for name, (what, fedit, redit) in CASES.items():
        run = a.work / name
        shutil.rmtree(run, ignore_errors=True)
        run.mkdir(parents=True)
        shutil.copytree(DATA, run / "data")
        shutil.copy(HERE / "defects.shex", run / "defects.shex")
        (run / "program.fossil").write_text(edit(program, *fedit) if fedit else program,
                                            encoding="utf-8")
        w = Case(name)
        harness.configure(run, w, edit(mapping, *redit) if redit else mapping)
        engines = harness.engines(w, a)
        result = {"case": name, "defect": what, "engines": {}}
        for engine in ["fossil", *PROCESSORS]:
            cmd, out = engines[engine]
            shutil.rmtree(run / "out", ignore_errors=True)
            (run / "out").mkdir()
            r = harness.measure(cmd, run, a.timeout)
            row = {"exit": r["exit"], "timed_out": r["timed_out"], "wall_s": round(r["wall_s"], 3)}
            if r["exit"] != 0:
                stage = "compile" if engine == "fossil" else "run"
                row.update(reported=stage, diagnostic=first_error(r["stderr"] + r["stdout"]))
            else:
                nt = run / out
                row["triples"] = triples_in(nt)
                conforms, bad = validate(nt) if row["triples"] else (False, ["no triples"])
                row["conforms"] = conforms
                if name == "base":
                    row["reported"] = "ok" if conforms else "BASE DOES NOT CONFORM"
                else:
                    row["reported"] = "silent" if conforms else "validation"
                if bad:
                    row["violations"] = bad
                warn = first_error(r["stderr"])
                if warn:
                    row["stderr"] = warn
            result["engines"][engine] = row
            print(f"{name:18} {engine:12} {row['reported']:10} {row.get('diagnostic', '')[:90]}",
                  flush=True)
        cases.append(result)

    base = cases[0]["engines"]
    if any(e["reported"] != "ok" for e in base.values()):
        sys.exit(f"the base case is not ok for every engine: {json.dumps(base)}")

    versions = harness.versions(a)
    a.out.parent.mkdir(parents=True, exist_ok=True)
    a.out.write_text(json.dumps({
        "suite": "defects",
        "generated_by": "mapping/.tools/venv/bin/python mapping/defects/defects.py " + " ".join(sys.argv[1:]),
        "commit": versions["commit"],
        "dirty": versions["dirty"],
        "date": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "host": {"cpu": versions["cpu"], "cores": os.cpu_count(), "memory_gib": versions["memory_gb"],
                 "os": versions["machine"]},
        "runs": 1,
        "versions": {k: versions[k] for k in ("fossil", "rmlmapper", "java", "morph_kgc",
                                               "sdm_rdfizer", "python")},
        "validator": "rudof (pyrudof " + harness.subprocess.run(
            [a.python, "-c", "import pyrudof; print(pyrudof.__version__)"],
            capture_output=True, text=True).stdout.strip() + ")",
        "data": "workloads/gtfs/data/1 (AGENCY.csv, ROUTES.csv)",
        "cases": cases,
    }, indent=2, ensure_ascii=False) + "\n")
    print(f"wrote {a.out}")


if __name__ == "__main__":
    main()
