# mapping: fossil against the RML processors

The same graph built from the same inputs by fossil and by three RML processors. Each run measures
time, memory and output size, and the triples are compared, because a speed figure for two programs
that build different graphs measures nothing.

## What it answers

1. **Cost.** For each engine and input size: the wall time, the CPU time, the peak memory and the
   size of what was written.
2. **Equivalence.** Whether fossil and each processor define the same set of triples. They are compared
   as RDF terms, and again as values (IRIs percent-decoded, numbers compared as numbers), so that a
   difference in spelling is not mistaken for a different graph.
3. **Where fossil's time goes.** The fossil host reports `compile_ms` (describing each source on
   DuckDB, reading the shapes, checking the program and lowering it to its queries, one per vertex type) and `run_ms`
   (running that query on DuckDB and writing its rows as N-Triples).

## Engines

| engine | version | how it runs |
|---|---|---|
| `fossil` | the fossil-lang commit `driver/Cargo.toml` pins | `driver/`: the host fossil-lang's `crates/fossil-sql/tests/support` is, natively. fossil runs nothing since fossil-lang PR 71: the driver describes the sources and compiles the program to `fossil_sql::artefact()`, one query per vertex type whose rows are the triples, and runs them on an in-memory DuckDB (the `duckdb` crate at fossil-lang's pin, bundled), writing its rows as N-Triples as they arrive |
| `rmlmapper` | 8.1.0 | `java -Xmx8g -jar rmlmapper-8.1.0-r380-all.jar -m mapping.rml.ttl -s nquads` |
| `morph-kgc` | 2.10.0 | its default of two processes per CPU |
| `morph-kgc-1p` | 2.10.0 | `number_of_processes=1`, which separates its parallelism from its algorithm |
| `sdm-rdfizer` | 4.7.5.15.4.1 | `remove_duplicate: yes`, one output file |

`setup.sh` installs the three processors at these versions. Each processor runs the mapping in
`mapping.rml.ttl`. Morph-KGC reads neither RML-IO source description, so `engines/morph_dialect.py`
rewrites only the source description into the form Morph-KGC reads:

- a relative path becomes the path literal it reads;
- a CSVW table becomes its own "tabular view" (an `rml:query` run on DuckDB), because its fallback
  delimiter sniffer takes the `.` in `Person.id` for the delimiter.

## Workloads

### Synthetic: four programs from fossil-lang's `docs/programs`

The programs run unchanged (`workloads/synthetic/programs/`, copied from the pinned commit); only their data is scaled, by `workloads/synthetic/generate.py`,
deterministically from `--seed`. `rows` is the size of the main source.

| workload | what it exercises | sources | RML counterpart (`workloads/synthetic/rml/`) |
|---|---|---|---|
| `hello` | one subject template and one property | 1 | one triples map |
| `reviews` | an edge built from the target's template, no join | 2 | a template object map |
| `shop` | a filter, and an edge through a join on a foreign key | 2 | a referencing object map with a join condition |
| `relationship` | LDBC-SNB's `\|`-delimited files, two many-to-many relations | 5 | a triples map per relationship file, with a CSVW dialect |

The mappings are written by hand in RML-Core (`http://w3id.org/rml/`). Where a mapping and its
program are not the same text, the generator makes them define the same graph:

- **`shop`'s `where`.** RML-Core has no filter, so every generated user is an adult and the filter
  keeps every row.
- **`relationship`'s joins.** The program joins `person.csv` to each relationship file; the mapping
  reads the relationship file alone. Every id resolves, so the two agree.
- **LDBC's repeated header.** `person_knows_person.csv` is headed `Person.id|Person.id_1`, the name
  fossil's profiler gives the second column, because no RML processor can address two columns that
  share a name.

### GTFS-Madrid-Bench

The usual benchmark for knowledge-graph construction (Chaves-Fraga et al., *Journal of Web
Semantics* 65, 2020), in its CSV distribution:

- **Data.** `../workloads/gtfs/generate.sh`, shared with the other benchmarks of this repository, runs the benchmark's own generator from its Docker image,
  pinned by digest. `rows` is the scale factor.
- **Mapping.** `upstream.rml.ttl` is the benchmark's `mappings/gtfs-csv.rml.ttl`, unchanged, in
  legacy RML.
- **Program.** `gtfs.fossil` and `gtfs.shex` are written here so that they define the same graph,
  with one fossil mapping per upstream triples map.

Materialisation only: the benchmark's queries evaluate virtual knowledge graphs and are out of
scope. At scale 1 the input is ten files and 63,250 rows.

Two departures. The first is on both sides:

- **Five IRIs read whole from a column are left out.** `foaf:page` (three times), `gtfs:fareUrl`
  and `gtfs:routeUrl` take a URL column as an IRI (`rml:reference` with `rr:termType rr:IRI`).
  fossil at the pinned commit types the column as a string, which a field its shape declares
  `IRI` refuses (`type/property-mismatch`), and an interpolation would percent-encode the URL; so
  `gtfs.fossil` does not write them and the processors run the mapping without them
  (`fragment.py --without-reference-iris`). IRIs minted from a template (`routeType`,
  `locationType`, `wheelchairAccessible`) stay on both sides.

The second is on fossil's side only:

- **`shapes_0` is a quadratic self-join.** It links a shape to its points by joining `SHAPES.csv`
  to itself on `shape_id`: 107 million pairs at scale 1, for 58,540 distinct triples. The
  processors run it as published. `gtfs.fossil` reads each point once, which defines the same
  triples. Written as the join, fossil's executor refused the run at its 2 GiB pool before
  fossil-lang PR 71 removed it; the query now runs on DuckDB, so whether the join is kept is the
  first thing to measure again. The table says which side did which.

## Metrics and protocol

- **Time.** Wall time of the whole process, so JVM and Python start-up are in it, plus CPU time
  (user + system) over every process of the run. fossil's wall time includes its compile, which
  describes every source on DuckDB before the run reads it.
- **Memory.** The peak resident set of the process tree, sampled every 20 ms, and the exact peak of
  the largest single process (`wait4`). The two differ for Morph-KGC, which forks workers. The JVM
  gets `-Xmx8g`. fossil's is DuckDB's, at its defaults (80% of the machine's memory, spilling to
  disk past it).
- **Output.** Every engine writes N-Triples, fossil included: its column is the rows of its query,
  one triple a line, in the order the query gives them (by subject).
- **Repetitions.** `--repeat` runs per point (3 by default); the summary takes the median. A failure
  or a timeout (`--timeout`, 30 minutes by default) is recorded once, and that engine is not run
  again at that size.
- **Equivalence.** Checked up to `--verify-max` rows: fossil's N-Triples, ⟦P⟧ itself, against each
  processor's, as sets of RDF terms and as sets of values.
- **Environment.** `env.json` names the machine and every version.

## What it cannot say

- **Small inputs measure start-up.** At 1,000 rows, JVM and Python start-up are most of what is
  measured. Conclusions come from 100,000 rows and up.
- **Join work is not symmetric.** fossil resolves an edge against the target's vertices, while the
  synthetic RML mappings use a plain template where that defines the same triples. The joins the
  benchmark asks of both sides are `shop` and GTFS's referencing object maps.
- **fossil's time is DuckDB's.** fossil plans nothing at run time; what the `fossil` row measures
  is its compile plus DuckDB running the query fossil wrote. A second host (DuckDB-WASM in a
  browser) is not measured here.

## Divergences the first runs found

These are the runs of October 2026, with fossil's own executor, before fossil-lang PR 71 removed
it; the rows above that say "fossil, through …" are what fossil changed after them. At 1,000 rows
and at GTFS scale 1 (one repetition each), every engine writes the same number of
triples (388,558 and 395,953 in two generations at GTFS scale 1), every one of them the same value, and these are the differences
in spelling between them:

| divergence | where | who changes |
|---|---|---|
| `…/user6@shop.example` against `…/user6%40shop.example` | `reviews`, `shop` | fossil, through IRI-safe templates (decided) |
| `"526.0"` against `"526.00"` (`xsd:float`) | `shop` | fossil, through S5 |
| `"false"` against `"0"` (`xsd:boolean`) | GTFS, against Morph-KGC (960 triples) | nobody: both are the same `xsd:boolean`; fossil writes the canonical form |
| no percent-encoding in a template, and `https:%2F%2F…` for an IRI read from a column | SDM-RDFizer: `reviews`, `shop`, GTFS (2,238 triples) | SDM-RDFizer, against R2RML's IRI-safe rule |

Two differences that changed the graph were fixed in fossil before these figures. An all-digit
identifier lost its leading zeros (`agency/1` for `agency/00000000000000000001`, 1,495 triples at
scale 1), because the CSV reader typed the column as an integer; it now reads such a column as
text, as `DuckDB` does. And a program could not build an IRI outside `@subject`, so five
predicates minted from a code column (`…/RouteType/{route_type}`) were cut from both sides; a
string in a slot the shape declares `IRI` now denotes that IRI.


## Defects: when is a mistake in a mapping reported?

`defects/` asks the other question of the fossil paper (RQ1): not how fast, but when a defect is
reported. `base.fossil` and `base.rml.ttl` map GTFS-Madrid-Bench's agencies and routes (the kept
scale-1 generation) to `defects.shex`, where an agency's name and a route's agency are required.
Each case of `defects.py` changes one line of both, the same way:

| case | the defect |
|---|---|
| `unknown-column` | a column that does not exist (`agency_nam`) |
| `wrong-datatype` | a number (the route type) where the shape wants a string |
| `missing-required` | an agency's name, which the shape requires, is not written |
| `edge-wrong-type` | a route's agency points at routes |
| `two-templates` | a second mapping mints agencies under another IRI |
| `join-one-side` | a join condition that names one side only |

Every engine runs every case, and its run is classed `compile` (fossil refused the program before
reading data), `run` (the engine exited with an error), `validation` (it exited cleanly, and only
validating its output against `defects.shex` with rudof finds the defect) or `silent` (its output
conforms, so nothing finds it). The base case must be clean on every engine, or nothing is written.
The defects are ours, one per class: they say when a class is reported, not how often it occurs.

```sh
mapping/.tools/venv/bin/python mapping/defects/defects.py --tools mapping/.tools   # results/defects.json
```

## Running it

From the repository root:

```sh
bash mapping/setup.sh                                  # the processors, into mapping/.tools
(cd mapping/driver && cargo build --release)           # mapping/driver/target/release/fossil-bench
python3 mapping/run.py --tools mapping/.tools
python3 mapping/run.py --tools mapping/.tools --workloads gtfs --sizes 1,5,10
python3 mapping/summarise.py mapping/results > mapping/results/summary.md
python3 mapping/record.py mapping/results > results/mapping.json     # the repository's results shape
```

To measure another fossil, change the `rev` in `driver/Cargo.toml` (the same on every crate) and
copy `docs/programs/{hello,reviews,shop,relationship}` from that commit. The driver builds with
fossil-lang's toolchain, which `driver/rust-toolchain.toml` pins apart from the repository's.
