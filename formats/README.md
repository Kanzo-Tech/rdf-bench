# formats

One RDF graph written and read eight ways. One command writes
[`results/formats.json`](../results/formats.json), and the paper's `numbers.tex` copies every
measured figure from that file and from nowhere else:

```sh
mvn -B -q -f jelly/pom.xml package
cargo run --release -- --workload lubm-uba --scales 1,10,60 --runs 5
```

The first line builds the Jelly harness (Java 21 and Maven), which the second runs. The workload is
LUBM itself, [`lubm-uba`](../workloads/lubm-uba) ([below](#lubm-uba)), at 1, 10 and 60
universities; `--workload lubm` runs the generator in LUBM's shape with typed literals instead.

GAR is written by graphar-rdf at
[`v0.1.0-alpha.7`](https://github.com/Kanzo-Tech/graphar/releases/tag/v0.1.0-alpha.7)
(`e59f376`, by git rev), the release the paper describes; the results file names it in
`versions.graphar`.

The file has the shape the [repository README](../README.md#results) gives; each entry of
`workloads` holds the figures below.

## What it measures

The workload is [`lubm`](../workloads/lubm): universities in the shape of LUBM's, with the typed
literals LUBM lacks (integers, dates, language-tagged labels), and its SHACL shapes, to which it
conforms read closed, as graphar-rdf requires: the generator makes every subject for exactly one
shape, each of which fixes its class with a property shape on `rdf:type`. A scale is a number of universities, about 17,000
triples each.

The same triples are written eight ways:

| layout | what | written by |
| --- | --- | --- |
| `nt` | N-Triples | `oxttl` |
| `nt_gz` | N-Triples, gzip default level | `flate2` |
| `hdt` | HDT | the `hdt` crate, from the N-Triples |
| `spo` | one Parquet table, a row per triple: `subject, predicate, object, datatype, lang` as text, sorted by subject | `parquet`, zstd |
| `vp` | the vertical partitioning of Abadi et al. (VLDB 2007), as S2RDF's VP tables are: one Parquet file per predicate, `subject, object, datatype, lang` as text as in `spo`, sorted by subject (`vp/vp_<local name>.parquet`) | `parquet`, zstd, the row groups of `spo` |
| `zarr` | the Zarr layout of the earlier Zarr paper, as [ZarrDF](https://github.com/weso/ZarrDF) writes it: three term dictionaries in the root group's attributes, and `subject`, `predicate` and `object` arrays of id pairs with one chunk per term, gzip level 5 (`src/zarr.rs`) | `zarrs` |
| `gar` | GraphAr through `graphar-rdf`, chunks of 2^16 rows, each one row group: a table per shape, holding the subjects typed by it, an edge type per `sh:node` reference, `mapping.ttl` (RML-Core) and `shapes.ttl`, and each column's Parquet statistics with their distinct counts in every footer | `graphar-rdf`, zstd |
| `jelly` | [Jelly](https://w3id.org/jelly), RDF as a stream of Protocol Buffers frames: one flat stream of triples, preset `BIG_STRICT` (lookup tables of 4000 names, 150 prefixes and 32 datatypes), frames of 1024 rows, delimited (`jelly/`) | Jelly-JVM 4.0.1 on Apache Jena 6.2.0 |

and for each: `size_bytes` (and the number of files of GAR, VP and Zarr); `write_seconds`;
`load_seconds` (a full parse of the
N-Triples, opening the HDT file, and a full decode of the Jelly file); and `access_seconds` for six accesses, with `access_rows`,
the number of triples (or subjects, for the date range) each returns:

| access | asks |
| --- | --- |
| `subject` | every triple of one professor |
| `predicate` | every `ub:takesCourse` triple |
| `predicate_object` | `ub:name "Course 5"` |
| `date_range` | students enrolled in 2015 |
| `out_neighbourhood` | the courses one student takes |
| `in_neighbourhood` | the students who take one course |

graphar-rdf's writer assumes the producer's typing: it takes each subject with the label of the
shape it was made for, and checks only what placing a triple checks (columns, datatypes,
cardinalities, references, the class a shape fixes); v0.1.0-alpha.7 has no validator. Here the
producer is the workload's generator: for `lubm` each subject is labelled with the shape that fixes
the class of its `rdf:type`, the subjects in IRI order, and the labelling is done once, outside
`write_seconds.gar`.

On local files (`access_seconds`), SPO, VP and GAR are read by DuckDB, VP through the one table of
the bound predicate, or the `UNION ALL` of every table when the predicate is unbound (`subject`), as
a VP reader does, GAR through the mapping's
triples maps as a `UNION ALL`, all of them (`gar_view`) or only those that can hold the bound
predicate (`gar`; the date range asks the `Student` table's typed column instead); HDT and Zarr by
their triple patterns; Jelly, a stream with no access path, by a full decode that counts the
triples matching. Every time is the median of `--runs` runs after one unmeasured run.

Over object storage (`access_remote`), each access is read cold, by a reader with nothing but the
bucket, and counted: `requests` (GETs, whole or a byte range, HEADs and LISTs) and the `bytes` the
GETs return. Every layout is read through an `object_store` that counts each call, which is one
HTTP request to an S3-compatible bucket. SPO, VP and GAR are read by DataFusion with filter pushdown
and the page index, registering only the tables the query names and each from its files by name,
never by listing: GAR's chunks are named by the graph document, the table's information file and
its count files (a GET each), as GraphAr's path conventions derive them; Zarr by its pattern reader, which
first reads the group (and so all three dictionaries); HDT, gzipped N-Triples and Jelly have no
partial access, and are one GET of the whole file.

VP registers only the tables its query names, each from its one file, like SPO.

Every layout must return the same count for every access, locally and remotely, and the whole
graph from SPO, VP and GAR must be the triples written, or the run fails; and GAR's triples, read
through the mapping's triples maps, must be exactly SPO's as a set of `(subject, predicate, object)`
texts. (v0.1.0-alpha.7 has no reader in Rust; `roundtrip/` reads every graph back through the
reference reader, `@kanzo-tech/graphar/rdf`, and the RML processors.)

Jelly is written and read by its reference implementation, Jelly-JVM, because no Rust one exists:
`rdf-writer-jelly` and `rdf-reader-jelly` 0.5.0 on crates.io are empty scaffolds. The harness,
`jelly/src/main/java/bench/Jelly.java`, is its own Maven project with every version pinned in its
`pom.xml`, and the suite runs it once per scale (`src/jelly.rs`) on the N-Triples it wrote: it
parses them into memory unmeasured, as the suite holds its triples before writing the other
layouts, and times the write, the decode and each access in the JVM, as the suite times, so JVM
start-up is in none of them and the one unmeasured run is the JIT's warm-up. Its times are a JVM's
against the other layouts' Rust; its size and its requests depend on no runtime.

ZarrDF itself is not run: at its only commit (`f4652c4`) it chunks the triples in input order
rather than by term id, stores the subject and predicate ids in every array, and offsets the rows
of every term past the 10,000th, so a lookup returns another term's triples or `ChunkNotFound`.
`src/zarr.rs` writes the layout it describes with those three corrected. It encodes the store in
memory and writes its keys as plain files, as every other layout is written: zarrs'
`FilesystemStore` syncs each file before it returns (on macOS an `F_FULLFSYNC`), which no other
writer here does. Zarr writes one file per term, so its write time is mostly that of creating
files: 37,420 at one university.

## lubm-uba

`--workload lubm-uba` runs the suite on [`workloads/lubm-uba`](../workloads/lubm-uba): the data of
LUBM's generator UBA 1.7, with the entailments its 14 queries need materialised, at a number of
universities (`--scales 1,10,60` is LUBM(1,0), LUBM(10,0) and LUBM(60,0); at one university 137,931
triples, of which UBA writes 100,543). The results file names it in each entry's `workload`, with
`triples_generated` the triples UBA wrote. What changes:

- **The accesses are the six of `lubm`, re-expressed over UBA's data** (its `queries.json`): the
  triples of `AssociateProfessor0` of `Department0`, every `ub:takesCourse`, `ub:name "Course5"`,
  the courses `UndergraduateStudent7` takes and the students of `Course5`. UBA writes no typed
  literal, so the date range is `literal_range`: the `ub:name`s between `"GraduateStudent10"` and
  `"GraduateStudent19"` by lexical form, read by GAR through the `name` columns like any bound
  predicate. This suite reads single triple patterns (HDT, Zarr and Jelly have no join), so
  LUBM's 14 queries are not run here; `tpf/` runs them, and the workload checks their answers.
- **GAR is typed by the generator's shape map**: each subject labelled with the shape the
  generator's shape map gives its node, because lubm-uba's shapes fix no class: after
  materialisation a node has several, and `rdf:type` is a set column.
