# partitioned

A graph larger than one wasm instance's memory (4 GiB) written as Apache GraphAr in the browser
by Web Workers that share nothing. Each worker runs one wasm instance, the spill is Arrow IPC on
OPFS, and the graph is written by ranges of vertex chunks with graphar-parquet's `VertexWriter`
and `EdgeWriter`. Two plans give the same ids, a subject's position among the subjects in
lexicographic order (HDT's dictionary), and write the same bytes:

| plan | how an edge's ends become ids |
| --- | --- |
| **E17** | Each subject is hashed (xxh3, 64 bits) where the sources are read. After each IRI range is sorted, a map `hash -> id` per range resolves the ends, so every spill after the edge scatter carries integers. A collision is refused. |
| **E18** | External sorting by IRI and merge-joins, with no hash and no map. The edges travel by destination range as `(src IRI, dst IRI)`, are sorted and merge-joined into `(src IRI, dst id)`, then travel by source range, are sorted and merge-joined into `(src id, dst id)`. An edge twice is kept once. |

Both plans:
- sample the IRIs for the range bounds;
- number the subjects as GraphAr Spark's `IndexGenerator` does (`id = offset + rank`);
- compare an IRI with the bounds as the `u128` of the 16 bytes after their common prefix (E1);
- write the `key` column as `DELTA_BYTE_ARRAY`.

`src/lib.rs` holds E17 and `src/sorted.rs` holds E18. Each stage is a function from inputs to
outputs. The tests run the plans in one thread and check that:
- any K and any number of workers write the same files;
- E18's files are E17's, byte for byte;
- the graph is the sources.

## Run

```sh
cargo test --release                  # the plans, natively
./build.sh                            # web/pkg: needs a wasm-capable clang and wasm-bindgen-cli 0.2.120
cd web && python3 -m http.server 8081 &
PLAN=./e18.js node run.mjs '{"workers":4,"discard":true,"p":{"n":64000000,"m":320000000,"vertex_chunk":1048576,"edge_chunk":1048576,"k":125,"lz4":true,"iri":true,"delta_keys":true}}' >> ../runs/e17-e18.jsonl
cd .. && CHROMIUM=<version> python3 record.py runs/e17-e18.jsonl > ../results/partitioned.json
```

`run.mjs` drives headless Chromium through Playwright. With `discard`, the graph's files are
counted and dropped: in a deployment they go to the cloud store, and OPFS is kept for the spill.

## The workload

The workload is generated in the workers, so the time includes generation:
- **Subject `i`:** `http://example.org/person/` followed by `md5(i)` in hex, 58 bytes. This is
  the worst case for front coding, since only the namespace is shared.
- **Edge `j`:** from `(j·2654435761 + 12345) mod n` to `mix(j) mod n`.

`n` is the number of vertices and `m` the number of edges, with `m = 5n`. E14–E17 used a
destination linear in `j`, which repeated every edge `m/n` times. The edges here are distinct up
to a handful of collisions, which both plans drop.

## Results (`results/partitioned.json`)

The runs used 4 workers, one run per row, in Chromium 157 headless on 4 cores and 15.7 GiB.

| edges | plan | s | spilled | OPFS peak | wasm / worker |
| --- | --- | --- | --- | --- | --- |
| 40M | E17 | 52.8 | 2.6 GiB | 1.6 GiB | 425 MiB |
| 40M | E18 | 81.9 | 9.0 GiB | 5.6 GiB | 850 MiB |
| 320M (LZ4, graph discarded) | E17 | 452.7 | 14.7 GiB | 6.6 GiB | 480 MiB |
| 320M (LZ4, graph discarded) | E18 | 625.3 | 41.9 GiB | 24.9 GiB | 1.1 GiB |

E18 rows are with E1 applied to the sort as well. Sorting by string instead of by the `u128` head
gives 103.3 s at 40M and 885.4 s at 320M.

- **Same graph:** both plans write the same files, with the same print and edge count at each scale.
- **Where E18's time goes:** the two merge-join stages, 212 s and 157 s at 320M. They move the
  IRIs, 58 bytes each, through two more scatters and two more sorts, where E17 moves 8-byte
  integers. That also accounts for its spill (2.8×) and its memory (2.3×).
- **OPFS quota:** at 320M, E18's peak is above the 10 GiB that `navigator.storage.estimate()`
  reports, and this headless profile did not enforce it. A browser that does would refuse E18 at
  that scale, but not E17.
- **E2, front coding inside the spill runs** (`sorted::front`, measured natively on one
  destination range at 40M): 78.0 B/edge in IPC with LZ4, against 67.7 B/edge with the batches
  sorted and front-coded. That is 13% less on these IRIs, whose md5 suffixes do not compress.
