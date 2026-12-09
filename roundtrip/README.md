# roundtrip

The round trip the paper's proposition states: an RDF graph *g* typed by closed shapes Σ is written
as GraphAr by `graphar-rdf`, and the RML mapping *M*<sub>Σ</sub> it writes beside the tables, run by
an independent processor over those tables, gives back *g*, up to the canonical lexical forms of
the literals stored natively. Both serializations of the mapping are run: `mapping.ttl` (RML-Core)
and `mapping.r2rml.ttl` (R2RML). One command writes [`results/roundtrip.json`](../results/roundtrip.json):

```sh
bash roundtrip/setup.sh                      # RMLMapper 8.1.0 (sha1-checked) and a venv from requirements.lock
pg_ctlcluster 16 main start                  # any PostgreSQL the DSN reaches; 16.15 was measured
roundtrip/.tools/venv/bin/python3 -I roundtrip/run.py --scales 1,10,60 \
  --pg "host=127.0.0.1 port=5432 user=postgres password=postgres" \
  --rmlmapper roundtrip/.tools/rmlmapper-8.1.0-r380-all.jar
```

`run.py` builds `src/main.rs` (cargo, Rust 1.90), generates LUBM with
[`workloads/lubm`](../workloads/lubm) into `roundtrip/out/` if it is not there, and writes every
graph under `roundtrip/out/<graph>/graph`.

## What runs

| step | what | version |
| --- | --- | --- |
| write | `src/main.rs`: `graphar_rdf::write`, each subject typed by its class (`by_class`), as graphar-rdf's `examples/write.rs` does; a graph that does not conform is refused | `graphar-rdf` at [`a78f514`](https://github.com/Kanzo-Tech/graphar/commit/a78f514be23b90cc3b0354bfbc4cfcb20130f981) by git rev |
| `graphar-rdf/read` | graphar-rdf's own reader, in process — not independent, the reference the processors are held beside | the same rev |
| load | every vertex and edge table into DuckDB, and into PostgreSQL | DuckDB 1.5.6 (Python), PostgreSQL 16.15 |
| `morph-kgc/{duckdb,postgresql}/{rml,r2rml}` | Morph-KGC, one process | 2.10.0 |
| `rmlmapper/postgresql/{rml,r2rml}` | RMLMapper (it reads no DuckDB) | 8.1.0-r380, Java 21 |

The loading, the runs of each processor and the comparison are graphar's
`conformance/rml/run.py` at the same rev, **vendored unchanged** as [`rml/run.py`](rml/run.py);
`run.py` checks its SHA-256 before it imports it, calls its functions, and adds only the timing and
the second comparison below. Its docstring lists what it rewrites for Morph-KGC's defects F6–F8
(the mapping's source description and the column names Morph-KGC clobbers; no triples map is
changed) and the one RMLMapper defect it explains, F5.

## The corpus

| graph | shapes | why |
| --- | --- | --- |
| `quijote` | `corpus/quijote.shex` (ShExC, `CLOSED`) | the paper's running example; must round-trip exactly |
| `quijote-050` | the same | the example with `ex:age "050"^^xsd:integer`: comes back `"50"`, equal only up to canonical forms |
| `people-shex`, `people-shacl` | graphar-rdf's test fixture, ShEx and SHACL | dates, booleans, `xsd:int`, IRIs, multi-valued strings and language tags; its input holds `"031"^^xsd:integer` and `"0"^^xsd:boolean` |
| `lubm` 1, 10, 60 | `workloads/lubm`'s SHACL | 17,027 / 170,442 / 1,022,466 triples |

`quijote.shex` is the paper's schema with `BASE <http://ex.org/shapes/>` added: graphar-rdf
refuses the relative labels `<Character>` and `<Mount>` with no base. The people shapes do not say
`CLOSED`; graphar-rdf reads every shape closed. No graph has a blank node, and `run.py` refuses one
that does.

## What it records

For each graph: `triples` (distinct, of the input), `triples_written` (graphar-rdf's count),
`write_seconds`, the rows per table, and `load_seconds` per database. For each run:

- `triples_read`: distinct triples of the processor's output;
- `as_written`: the output against the input with only RDF 1.1's identity of a simple literal and
  its `xsd:string` twin applied;
- `canonical`: the same after run.py's `canon` on both sides, which writes an integer or boolean in
  its canonical lexical form (`"050"` → `"50"`, `"0"` → `"false"`), the form graphar-rdf stores;
  `explained` when every difference is a defect run.py's `defect` names.

No graph has a blank node, so two graphs are isomorphic exactly when their sets of triples are
equal, and that is the comparison made. Up to 200,000 triples (every graph but LUBM 60) run.py's
own `compare` — rdflib's `to_isomorphic` and `graph_diff` — is run as well, recorded as
`rdflib_to_isomorphic`, and must agree. At LUBM 60 it is not: the first full run held rdflib's
graphs of a million triples side by side and was killed by the kernel on the 15.7 GiB host.

- `round_trip`: `canonical` isomorphic or explained — the proposition, for that run;
- `seconds`: the processor's wall time (mapping rewrite, process start, run), without rdflib's
  parse of its output; for `graphar-rdf/read`, the in-process read alone;
- `missing_count`, `extra_count` and up to 8 `missing` and `extra` triples of each comparison that
  differs.

One run; the times are a single measurement on the host the file names, not a benchmark.

## The run in `results/roundtrip.json`

Every one of the 49 runs (7 graphs × 7 runs) round-trips: `canonical` is isomorphic, but for
RMLMapper on `people-*`, whose only differences are its two F5 booleans (`"t"`/`"f"` read from
PostgreSQL for `true`/`false`), which run.py explains. `as_written` is isomorphic for `quijote` and
LUBM at every scale, and differs exactly where the input holds a non-canonical literal:
`quijote-050` (`"050"` comes back `"50"`) and `people-*` (`"031"` → `"31"`, `"0"` → `"false"`),
for every reader, graphar-rdf's own included. Another suite's benchmark was running on the same
host during the run, so the seconds are indicative only.
