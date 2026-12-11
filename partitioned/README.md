# partitioned

A graph larger than one wasm instance's memory (4 GiB) written as Apache GraphAr in the browser
by Web Workers that share nothing. Each worker runs one wasm instance, the spill is Arrow IPC on
OPFS, and the graph is written by ranges of vertex chunks with graphar-parquet's `write_vertices`
and `write_edges`.

**A subject's id is its position among the subjects in lexicographic order**, as in HDT's
dictionary. The ids are computed as follows (E17):
1. A sample of the IRIs gives the bounds of K ranges.
2. Each range is sorted by IRI.
3. The subjects are numbered as GraphAr Spark's `IndexGenerator` does: `id = offset + rank`.

A 64-bit hash of each subject (xxh3), taken where the sources are read, is the join key. A map
`hash -> id` per range resolves an edge's ends, so every spill after the edge scatter carries
integers. The hash is never written, and two subjects with the same hash are refused. The `key`
column is `DELTA_BYTE_ARRAY`.

The tests run the plan in one thread and check three things:
- any K and any number of workers write the same files;
- the subjects of a small graph, sorted, are its vertices in id order;
- the graph is the sources.

**E18, measured and then removed.** E18 computed the same ids, and wrote the same bytes, from
external sorting by IRI and merge-joins alone, with no hash and no map:
1. The edges traveled by destination range as `(src IRI, dst IRI)`.
2. They were sorted and merge-joined into `(src IRI, dst id)`.
3. They traveled by source range.
4. They were sorted and merge-joined into `(src id, dst id)`.

E18 defines the ids, and E17 is how they are computed. The code that produced E18's rows in
`results/partitioned.json` is at commit `bc88163` (`src/sorted.rs`, `web/e18.js`).

## Run

```sh
cargo test --release                  # the plans, natively
./build.sh                            # web/pkg: needs a wasm-capable clang and wasm-bindgen-cli 0.2.120
cd web && python3 -m http.server 8081 &
node run.mjs '{"workers":4,"discard":true,"p":{"universities":3840,"n":0,"m":0,"vertex_chunk":1048576,"edge_chunk":1048576,"k":125,"lz4":true,"delta_keys":true}}' >> ../runs/m4.jsonl
cd .. && CHROMIUM=<version> python3 record.py runs/m4.jsonl > ../results/partitioned.json
```

`run.mjs` drives headless Chromium through Playwright. With `discard`, the graph's files are
counted and dropped: in a deployment they go to the cloud store, and OPFS is kept for the spill.

## The workload

The workload is generated in the workers, so the time includes generation.

**LUBM** (`"universities": U`): [`workloads/lubm-uba`](../workloads/lubm-uba), UBA 1.7's data
with the entailments of LUBM's queries materialised, made one university at a time where it is
read (UBA seeds each university by its index, so university `i` alone is what the whole run
writes for it). Worker `w` makes its slice of the universities, once for the vertices and once
for the edges:
- **The vertices** are the subjects. A university is typed wherever it is named, so another
  university's IRI is a subject of the university that is it; UBA names degrees from universities
  `0..1000` whatever `U` is, and university `k ≥ U` is a vertex of university `k mod U`. The
  `name` column is the subject's `ub:name`.
- **The edges** are the triples between two IRIs but `rdf:type`: about 83,000 a university, so 480
  universities are about 40M edges and 3,840 about 320M, the orders of the generated graph's runs.
  One vertex type and one edge type, as for the generated graph: the plan is what is measured.

**Generated** (`n` and `m`, no `universities`):
- **Subject `i`:** `http://example.org/person/` followed by `md5(i)` in hex, 58 bytes. This is
  the worst case for front coding, since only the namespace is shared.
- **Edge `j`:** from `(j·2654435761 + 12345) mod n` to `mix(j) mod n`.

`n` is the number of vertices and `m` the number of edges, with `m = 5n`. E14–E17 used a
destination linear in `j`, which repeated every edge `m/n` times. The edges here are distinct up
to a handful of collisions, and an edge that appears twice is kept once.

## Results (`results/partitioned.json`)

The runs used 4 workers, one run per row, in Chromium 157 headless on 4 cores and 15.7 GiB.

| edges | plan | s | spilled | OPFS peak | wasm / worker |
| --- | --- | --- | --- | --- | --- |
| 40M | E17 | 52.8 | 2.6 GiB | 1.6 GiB | 425 MiB |
| 40M | E18 | 81.9 | 9.0 GiB | 5.6 GiB | 850 MiB |
| 320M (LZ4, graph discarded) | E17 | 452.7 | 14.7 GiB | 6.6 GiB | 480 MiB |
| 320M (LZ4, graph discarded) | E18 | 625.3 | 41.9 GiB | 24.9 GiB | 1.1 GiB |
| 40M (graph discarded), #9's writer | E17 | 38.1 | 2.6 GiB | 0.9 GiB | 461 MiB |

The first four rows ran at graphar `5e115c4`, with streaming range writers. The last ran this
code, graphar at #9 (`825c138`), whose `write_vertices` and `write_edges` take a range's batches at
once. It writes the same graph (same print, same edge count). Holding the range costs 36 MiB more
per worker. Its peak and time are lower because the graph was discarded, so its files never
reached OPFS.

E17 compares an IRI with the range bounds as strings. E18 compared them as the `u128` of the 16
bytes after their common prefix (E1), in the scatter and in its sorts. Sorting by string instead of by the `u128` head
gives 103.3 s at 40M and 885.4 s at 320M.

- **Same graph:** E17 and E18 wrote the same files, with the same print and edge count at each scale.
- **Where E18's time goes:** the two merge-join stages, 212 s and 157 s at 320M. They move the
  IRIs, 58 bytes each, through two more scatters and two more sorts, where E17 moves 8-byte
  integers. That also accounts for its spill (2.8×) and its memory (2.3×).
- **OPFS quota:** at 320M, E18's peak is above the 10 GiB that `navigator.storage.estimate()`
  reports, and this headless profile did not enforce it. A browser that does would refuse E18 at
  that scale, but not E17.
- **E2, front coding inside the spill runs** (`sorted::front` at `bc88163`, measured natively on one
  destination range at 40M): 78.0 B/edge in IPC with LZ4, against 67.7 B/edge with the batches
  sorted and front-coded. That is 13% less on these IRIs, whose md5 suffixes do not compress.
