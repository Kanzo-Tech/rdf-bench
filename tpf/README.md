# tpf

One RDF graph published two ways on this host and queried by a client of each, after the
methodology of Verborgh et al., *Triple Pattern Fragments: a low-cost knowledge graph interface for
the Web* (JWS 2016): requests, bytes, time to the first and the last result, and the server's CPU,
per query, with 1, 2, 4 and 8 clients at once. One command writes
[`results/tpf.json`](../results/tpf.json):

```sh
mvn -B -q -f hdt/pom.xml package                 # rdf2hdt (hdt-java), Java 21 and Maven
(cd server && npm ci)                            # the TPF server
(cd client && npm ci && python3 -m venv .venv && .venv/bin/pip install -r requirements.txt)
cd client && node src/bench.mjs --workload lubm-uba --kind access --http httpfs --scales 1,10,60 \
  --runs 3 --runs-latency 1 --latencies 0,20 --clients 1,2,4,8
```

It needs Node 22, Python 3.11+, Java 21 and Cargo (for [`workloads/lubm-uba`](../workloads/lubm-uba),
which it runs to make each scale's N-Triples). The workload is LUBM itself: UBA's data with the
entailments materialised ([below](#lubm-uba)); `--kind access` asks its six single-pattern
accesses and not LUBM's 14 queries, which `--kind bgp` asks alone and no `--kind` with them.
`--workload lubm` runs the generator in LUBM's shape instead. With `--http fsspec` and
`--out ../../results/tpf-fsspec.json` the same run reads HTTP through fsspec.

On macOS, httpfs opens a connection per request and each one it closes holds its port in
`TIME_WAIT` for 30 s, out of 16,384: before each phase of clients at once the bench waits, untimed,
until fewer than 2,000 are held. Without the wait eight clients asking LUBM's queries ran out of
ports. Each scale's files are made once and kept under `--work`
(`/tmp/rdf-bench-tpf` by default), in `<workload>-<scale>/`.

## The two sides

| | TPF | GAR |
| --- | --- | --- |
| files | `data.hdt`, by hdt-java's `rdf2hdt` 3.0.10 (`hdt/`), and the index the server makes on first open | the graph as Apache GraphAr, by graphar-rdf through [`@kanzo-tech/graphar/write`](https://www.npmjs.com/package/@kanzo-tech/graphar) 0.1.0-alpha.7 (`client/src/write-gar.mjs`), each subject labelled with the shape that fixes its class: a table per SHACL shape, an edge type per `sh:node`, the RML-Core mapping beside them; chunks of 2^16 rows, Snappy (the package's only codec) |
| server | `@ldf/server` 3.3.0 (`server/`), its `HdtDatasource` (Node bindings of hdt-cpp, `hdt` 3.3.2), one worker, pages of 100 (the default), preset QPF | `client/src/static.mjs`: GET and HEAD of a file, whole or one byte range, and nothing else: no listing, compression or cache |
| client | Comunica `@comunica/query-sparql` 5.5.1, the server's dataset URL its one source; a new engine per cold query | `@kanzo-tech/graphar` 0.1.0-alpha.7: `attach` over DuckDB 1.5.5 in the client, read as RDF by `rdf(graph)` from `@kanzo-tech/graphar/rdf`; a triple pattern is `rdf(graph).match(pattern).sql`, a BGP the join of its patterns' queries on their shared variables (`client/src/gar.mjs`) |

Both servers are Node processes on 127.0.0.1, and both clients reach them through one counting
proxy (`client/src/proxy.mjs`, a process of its own), which counts every request and the bytes it
writes to the client's socket: status line, headers and body, as sent. That is `bytes`; `body_bytes`
is the bodies alone. Nothing is estimated.

The TPF server is the Node.js reference implementation, the one the TPF paper ran; the static
server has no logic of its own. Neither is tuned: neither caches, compresses or runs more than one
worker.

### DuckDB reads HTTP through httpfs or fsspec (`--http`)

The GAR client is DuckDB's Python package 1.5.5, whose `parquet` is built in, and `--http` picks
how it reads HTTP (`client/src/gar_engine.py`). `@kanzo-tech/graphar`, which is TypeScript, talks
to it in JSON lines (`client/src/gar.mjs`). Both modes read the same URLs through the same
counting proxy, and in both the external file cache (DuckDB ≥ 1.3) is off. The results record the
mode as `versions.gar_http`, with the httpfs or fsspec version beside it.

- `--http httpfs`: DuckDB's own `httpfs` extension (`INSTALL httpfs; LOAD httpfs`), which DuckDB
  downloads from extensions.duckdb.org; its other settings are left at their defaults. The
  requests and bytes are httpfs's. It does not issue fewer requests than fsspec: at `lubm` scale
  60 it issued about 17% more (2,402 against 2,050 over the twelve cold queries) for the same bytes
  within 0.3%. [`results/tpf.json`](../results/tpf.json) is this mode.
- `--http fsspec` (the default): the first host's egress proxy refused extensions.duckdb.org, and
  building the extension from source; neither `@duckdb/node-api` nor DuckDB-WASM (whose `parquet`
  is itself a download) reads a remote Parquet file without it. So HTTP goes through the one hook
  DuckDB offers any file system, an fsspec file system: one HEAD when DuckDB opens a file (its size
  and time, as httpfs's one HEAD gives them), and one ranged GET of exactly the bytes DuckDB reads,
  with no read-ahead and no cache across opens. The requests and bytes are therefore DuckDB's own
  reads, one GET each. [`results/tpf-fsspec.json`](../results/tpf-fsspec.json) is this mode.

## What it measures

The workload is [`lubm`](../workloads/lubm) (`client/src/workload.mjs`): the six accesses of
[`formats/`](../formats) — the triples of one subject, of one predicate, of one predicate and
object, a date range (`FILTER` on `xsd:date` for Comunica; the lexical form, between two dates,
for GAR), the out- and in-neighbourhood of a vertex — and six BGPs after LUBM's queries 1, 2, 4, 7, 8
and 9, which need no inference, adapted to the workload's vocabulary: Q2 loses its third edge (there
is no `undergraduateDegreeFrom`), Q4 asks `age` for LUBM's telephone, and the classes are the
workload's (`Student`, `Professor`, `Course`). The results file holds each as the SPARQL Comunica
ran. Every query is `SELECT *` without `DISTINCT`, so both sides count one row per solution.

For each query and each side:

- **cold**, `--runs` runs (`--runs-latency` under an added latency), the median by total time: a
  new Comunica engine; or a new DuckDB that attaches the graph (reading the graph document, the
  type documents, the count files and every chunk's footer) and then runs the query. GAR's `attach`
  holds what the attach alone cost. `first_ms` and `total_ms` start before the engine's first
  request.
- **session**, once: one client for the whole workload, the engine built or the graph attached once
  (`gar_attach`), each query then as it costs on its own.
- `rows` (both sides must agree, cold and session, or the run fails), `requests`, `bytes`,
  `body_bytes`, `request_bytes`, `first_ms`, `total_ms`, `server_cpu_ms` (every thread of the
  server's process tree, from `/proc/*/task/*/schedstat` on Linux, or each process's user and system
  time from `ps` (to 10 ms) elsewhere, as `host.cpu_time` records: `@ldf/server`'s master and worker, or the
  static server) and `client_cpu_ms` (Comunica's process, or the bench's process and DuckDB's).

`--latencies` makes the proxy hold every request that long before forwarding it, a stand-in for the
round trip to a server that is not on localhost: on localhost a request costs next to nothing, which
hides what a request count costs. `--clients` runs that many client processes at once, each the
whole workload as one session, per side, with no added latency: `total_ms` is from the start
signal to the last client's end, with the requests, bytes and server CPU of all of them, and
`clients`, each client's own time or what became of it.

A client that fails is recorded with its cause, and the run keeps its figures: `error` names each
failed client, and `clients` holds, per client, the error and `exit` (its exit code or signal) and
`peak_rss_bytes` (its process tree's resident memory, sampled every 200 ms from `/proc`). A query
that fails in the client (an HTTP error Comunica gives up on, a DuckDB error) is the client's own
`{"error"}` line, naming the query; a client killed from outside writes nothing, and the bench says
why from its exit: SIGKILL that the harness did not send, which is what the kernel's out-of-memory
killer sends, with the peak memory it had reached; a timeout, the harness's own kill. Every
response that was not a success is counted by the proxy by status, `http_errors` (`502` is the
proxy's own, for a connection the server refused or reset). Before this, a client that died was
read as a line it never wrote, and the results held `"undefined" is not valid JSON` in place of the
cause.

A query that runs past `--timeout` (900 s) is recorded with its error and no figures.

## Caveats

- Localhost: no network latency, bandwidth or TLS, but for the added latency, which is per request
  and fixed.
- Clients and servers share one host, its cores, and any other work on it.
- In `results/tpf-fsspec.json` the GAR client's HTTP is not httpfs's (above).
- GAR is written in Snappy, formats/'s GAR in zstd: `@kanzo-tech/graphar/write` sets no codec.
- TPF's HDT is made by hdt-java and read by hdt-cpp; formats/'s by the `hdt` crate.
- On the first host (4 cores, 15.7 GiB), at scale 60, 4 and 8 Comunica clients at once did not finish, and the results file holds the
  error for them: the host's memory limit (15.7 GiB) was reached and the kernel's OOM killer ended
  Comunica client processes of 1.6 and 3.0 GB resident (`lubm_q2` joins 72,000 students in the
  client), and with 8 the server also reset connections (the proxy's 502s). That run's results
  file holds a parse error in place of the cause (above); the bench now records it.

## lubm-uba

With `--workload lubm-uba` the queries are [`workloads/lubm-uba/queries.json`](../workloads/lubm-uba/queries.json),
the file the workload's generator checks against LUBM's published answers: the six accesses
re-expressed over UBA's data (the date range becomes `literal_range`, a `FILTER` on the lexical form
of `ub:name`, as `xsd:string` for Comunica), and **LUBM's 14 queries**, `lubm_q1` to `lubm_q14`, as
their basic graph patterns with the original constants (`University0`, `Department0`, …). The
entailments are in the data, so both clients run them as plain BGPs, with no reasoning: Comunica
over TPF, and GAR as the join of its patterns' queries. Both must count the same rows, and at one
university those are LUBM's answers (4, 0, 6, 34, 719, 7790, 67, 7790, 208, 4, 224, 15, 1, 5916).

Its GAR is written by [`gar-writer/`](gar-writer) rather than by `@kanzo-tech/graphar/write`:
lubm-uba's shapes fix no class (after materialisation `rdf:type` is a set, and a `GraduateCourse`
is also a `Course`), so each subject's label is the generator's `shape-map.txt`, not its class.
`gar-writer` is the same graphar-rdf, at the rev the package is built from (v0.1.0-alpha.7,
`e59f376`), taking each subject's shape from the generator's `shape-map.txt`, with the package's
Snappy and chunks of 2^16 rows; the client reads it with the package as it reads `lubm`'s. Its
build is Cargo's (`cargo run --release` in `gar-writer/`, which the bench runs).
