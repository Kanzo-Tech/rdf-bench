# scaling

The LUBM graph written as GraphAr while it streams in, at growing scales, and read back with more
and more threads. One command writes [`results/scaling.json`](../results/scaling.json):

```sh
cargo run --release -- --scales 1,10,60,240,600 --threads 1,2,4 --runs 3
```

## What it measures

The workload is [`lubm`](../workloads/lubm), whose generator hands out one university at a time
(about 17,000 triples each), so the graph is never held by the generator either.

**Writing.** At each scale the triples stream into `graphar_rdf::write` (graphar
[`v0.1.0-alpha.4`](https://github.com/Kanzo-Tech/graphar/releases/tag/v0.1.0-alpha.4), `8b19600`),
a stream of subjects, each typed by the shape that fixes its class as the generator made it, in chunks of
2^16 rows, zstd. Each write runs in a process of its own, so `peak_rss_bytes` is the write's own
peak resident memory, read from the kernel's `VmHWM`. Beside it, run the same way:

| entry | what |
| --- | --- |
| `write` | the graph written as its triples stream in: `seconds`, `peak_rss_bytes`, `triples`, and `gar_bytes` on disk |
| `generate` | the generator alone, every triple made and dropped: the share of `write` that is not the writer's, and the floor of the process's memory |
| `hold` | every triple held at once, as a writer handed the whole graph needs them: `peak_rss_bytes` only |

**Reading.** At the largest scale, DuckDB reads the vertex and edge tables through views over
their chunks, with `SET threads` to each of `--threads`, and times three queries:

| query | asks |
| --- | --- |
| `scan_group` | the students grouped by year of enrolment and age: one table scanned and aggregated |
| `two_hop_all` | for every department, the distinct courses its students take: two edge tables joined over the whole graph |
| `two_hop_one` | the professors who teach the courses one student takes: two hops from one vertex |

Each answers one number, and the answer must be the same at every number of threads, or the run
fails. Every write time is the median of `--runs` processes; every read time the median of
`--runs` runs after one unmeasured run.

The host is what it is: the results file records its cores and memory, and a speed-up is bounded
by the cores it had.
