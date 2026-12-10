# formats

One RDF graph written and read eight ways. One command writes
[`results/formats.json`](../results/formats.json), and the paper's `numbers.tex` copies every
measured figure from that file and from nowhere else:

```sh
mvn -B -q -f jelly/pom.xml package
cargo run --release -- --scales 1,10,60 --runs 5 --validate-scales 1,10,60
```

The first line builds the Jelly harness (Java 21 and Maven), which the second runs. The workload is
[`lubm`](../workloads/lubm) unless `--workload lubm-uba` names LUBM itself
([below](#lubm-uba)):

```sh
cargo run --release -- --workload lubm-uba --scales 1,8 --runs 5 --out ../results/formats-lubm-uba.json
```

Validate is measured at every scale. graphar-rdf validates SHACL in batches of 4096 focus nodes
since [`4c79402`](https://github.com/Kanzo-Tech/graphar/commit/4c79402b509bdb353404fcef92b1efc8751b0772),
which is what lets scale 60 (1,022,466 triples) fit on the 15.7 GiB host: the run peaked at 2.8 GB
resident. Before it, rudof's SHACL validator was run over every subject at once and was killed by
the kernel at 13.9 GB resident. Without `--validate-scales` every scale is validated.

The file has the shape the [repository README](../README.md#results) gives; each entry of
`workloads` holds the figures below.

## What it measures

The workload is [`lubm`](../workloads/lubm): universities in the shape of LUBM's, with the typed
literals LUBM lacks (integers, dates, language-tagged labels), and its SHACL shapes, to which it
conforms read closed, as graphar-rdf requires: every subject validates against exactly one shape,
each of which fixes its class with a property shape on `rdf:type`. A scale is a number of universities, about 17,000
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
| `gar` | GraphAr through `graphar-rdf`, chunks of 2^16 rows, each one row group: a table per shape, holding the subjects typed by it, an edge type per `sh:node` reference, `mapping.ttl` and `mapping.r2rml.ttl`, and each column's Parquet statistics with their distinct counts in every footer | `graphar-rdf`, zstd |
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

GAR is written twice, under graphar-rdf's two typings, and `write_seconds` holds both: `gar`
under `Typing::Assume` with the shape map by class (a subject has the type whose shape fixes the
class of its `rdf:type`, which the caller vouches for), the layout every other figure measures;
and `gar_validate` under `Typing::Validate`, where rudof's SHACL validator computes the maximal
valid shape map over every subject and shape, and the writer also saves the shapes as
`shapes.ttl`. `validate_share` is the share of the validated write spent typing,
`(gar_validate − gar) / gar_validate`. The two writes must be the same graph, every table, count
file, information file and mapping byte for byte (Validate's graph document differs only in naming
`shapes.ttl`), or the run fails. `--validate-scales` limits the scales Validate is measured at, and
the results file records them in `gar_validate_scales`; `gar_validate` and `validate_share` are
`null` elsewhere.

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
graph from SPO, VP and GAR must be the triples written, or the run fails; and GAR read back by
graphar-rdf through its mapping must be exactly the set of triples written.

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
`src/zarr.rs` writes the layout it describes with those three corrected.

## lubm-uba

`--workload lubm-uba` runs the suite on [`workloads/lubm-uba`](../workloads/lubm-uba): the data of
LUBM's generator UBA 1.7, with the entailments its 14 queries need materialised, at a number of
universities (`--scales 1,8` is LUBM(1,0) and LUBM(8,0): 137,931 and 1,367,700 triples, of which
UBA writes 100,543 and 1,001,418). The results file names it in each entry's `workload`, with
`triples_generated` the triples UBA wrote. What changes:

- **The accesses are the six of `lubm`, re-expressed over UBA's data** (its `queries.json`): the
  triples of `AssociateProfessor0` of `Department0`, every `ub:takesCourse`, `ub:name "Course5"`,
  the courses `UndergraduateStudent7` takes and the students of `Course5`. UBA writes no typed
  literal, so the date range is `literal_range`: the `ub:name`s between `"GraduateStudent10"` and
  `"GraduateStudent19"` by lexical form, read by GAR through the `name` columns like any bound
  predicate. This suite reads single triple patterns (HDT, Zarr and Jelly have no join), so
  LUBM's 14 queries are not run here; `tpf/` runs them, and the workload checks their answers.
- **GAR is typed by the generator's shape map**, `Typing::Assume` with each subject's shape by
  node (`ShapeMap::Nodes`), because lubm-uba's shapes fix no class: after materialisation a node
  has several, and `rdf:type` is a set column. `Typing::Validate`, rudof's validator over the same
  shapes, must type every subject the same way: the two graphs are held byte for byte the same,
  as for `lubm`.
