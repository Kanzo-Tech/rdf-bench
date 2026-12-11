# lubm-uba

LUBM, the Lehigh University Benchmark (Guo, Pan and Heflin, *LUBM: A benchmark for OWL knowledge
base systems*, J. Web Semantics 3(2–3), 2005), as the systems that evaluate RDF stores on it use
it — RDF-3X, HDT, Triple Pattern Fragments with Comunica, S2RDF: the data of LUBM's own generator,
the entailments its 14 queries need **materialised into the data**, and the 14 queries run as plain
basic graph patterns, with no reasoner at query time.

```sh
cargo run --release -- <universities> <dir> [--answers]
```

writes `<dir>/data.nt` (the materialised graph, N-Triples), `<dir>/shapes.ttl` and
`<dir>/shape-map.txt`. With `--answers` it also counts every query of [`queries.json`](queries.json)
and, at one university, holds the 14 to LUBM's published answers, failing on any difference.

[`workloads/lubm`](../lubm) stays beside it: a generator *in the shape of* LUBM, with the typed and
language-tagged literals LUBM lacks. The suites take either (`--workload lubm-uba`).

## Provenance of the data

**UBA 1.7 ported, not run.** LUBM's generator is UBA 1.7 (`edu.lehigh.swat.bench.uba`, Java),
distributed from `swat.cse.lehigh.edu`; that host is refused by the egress proxy of the machine this
was built on, so the generator could not be fetched. [`src/uba.rs`](src/uba.rs) is a port of its
`Generator`: the same classes and properties, the same ranges and ratios (15–25 departments a
university, 7–10 full professors a department, 8–14 undergraduates per faculty member, …), the same
draws in the same order from the same pseudo-random generator — `java.util.Random`, reimplemented
bit for bit and tested against a JDK's — seeded per university as UBA seeds it (`-index 0 -seed 0`,
its defaults). Where UBA writes a value as a typed node inside a property
(`<ub:undergraduateDegreeFrom><ub:University rdf:about="…"/></ub:undergraduateDegreeFrom>`), the
triples that RDF/XML denotes are emitted: the edge and the value's `rdf:type`.

What the port does not carry over: the per-file `owl:Ontology` header UBA writes into each
department's file (its type, an `rdfs:comment` and an `owl:imports`, about the file's own relative
IRI: not data about a university), the log, and the DAML writer.

The evidence that the port is UBA: at one university, **every one of LUBM's 14 queries returns the
answer LUBM publishes for LUBM(1,0)** (below). Those answers depend on the exact draws — which
course each student takes, who advises whom, which universities degrees are from — so a port whose
draws differed would not reproduce them. **And the original agrees**: on 10 December 2026, on a
host that could reach `swat.cse.lehigh.edu`, UBA 1.7
(`java edu.lehigh.swat.bench.uba.Generator -univ 1 -onto http://swat.cse.lehigh.edu/onto/univ-bench.owl`)
wrote 15 OWL files; converted to N-Triples, without their 30 `owl:Ontology` header triples, they are
100,543 triples, the same set as `generate(1)`, and all of them are in the materialised `data.nt`.

`university(i)` is university `i` alone, materialised: UBA seeds each university by its index and
names degrees from a fixed range of 1,000, and no rule derives across universities, so the
universities one by one are the graph (a test holds it at three). A generator spread over workers
(`partitioned/`) makes each where it is read.

The IRIs are UBA's: `http://www.University0.edu`, `http://www.Department0.University0.edu`,
`http://www.Department0.University0.edu/FullProfessor3`, …, in the ontology
`http://swat.cse.lehigh.edu/onto/univ-bench.owl#` (`ub:`), the namespace the LUBM queries use. Every
literal is untyped, as UBA writes it.

| universities | triples UBA writes | entailed | triples | subjects |
| --- | ---: | ---: | ---: | ---: |
| 1 | 100,543 | 37,388 | 137,931 | 17,174 |
| 7 | 884,143 | 323,311 | 1,207,454 | 144,612 |
| 8 | 1,001,418 | 366,282 | 1,367,700 | 163,552 |

So scale 1 is LUBM(1,0), about 0.1 M triples as generated, and scale 8 is LUBM(8,0), 1.0 M as
generated and 1.37 M materialised.

## The entailments

[`src/materialise.rs`](src/materialise.rs) is a fixpoint of explicit rules, each an axiom of
`univ-bench.owl`, over the triples UBA wrote: every rule is applied until none derives a new
triple. The axioms are transcribed in that file's tables, one line each:

| rule | axioms | what the queries need of it |
| --- | --- | --- |
| class hierarchy | `rdfs:subClassOf` among named classes, e.g. `FullProfessor ⊑ Professor ⊑ Faculty ⊑ Employee ⊑ Person`, `UndergraduateStudent ⊑ Student ⊑ Person`, `GraduateStudent ⊑ Person`, `GraduateCourse ⊑ Course`, `Department ⊑ Organization`; and the named conjunct of each defined class (`Chair ⊑ Person`, `Chair ⊑ Professor`) | Q4 (`Professor`), Q5 and Q13 (`Person`), Q9 (`Faculty`, and `Course` for graduate courses) |
| defined classes | `Chair ≡ Person ⊓ ∃headOf.Department`, `Student ≡ Person ⊓ ∃takesCourse.Course`, `Employee ≡ Person ⊓ ∃worksFor.Organization`, `TeachingAssistant ≡ Person ⊓ ∃teachingAssistantOf.Course`, `Director`, `Dean`: a node with the conjunct and such an edge is a member | Q12 (`Chair`); Q6–Q10 (`Student`: a graduate student is one only by taking a course) |
| property hierarchy | `headOf ⊑ worksFor ⊑ memberOf`; `undergraduateDegreeFrom`, `mastersDegreeFrom`, `doctoralDegreeFrom ⊑ degreeFrom` | Q5 (faculty are members of their department), Q12 (the chair works for it), Q13 |
| inverses | `memberOf ≡ member⁻`, `degreeFrom ≡ hasAlumnus⁻`, both ways | Q13 (`hasAlumnus`) |
| transitivity | `subOrganizationOf` | Q11 (a research group is a sub-organization of its university) |
| domains and ranges | of `advisor`, `degreeFrom` and its subproperties, `hasAlumnus`, `member`, `publicationAuthor`, `subOrganizationOf`, `teacherOf`, `teachingAssistantOf` | none: on this data they type nothing the class hierarchy does not |

Nothing else is derived: no membership that only an existential with no named witness entails
(`ResearchAssistant ⊑ ∃worksFor.ResearchGroup` would make every research assistant an `Employee`;
no query asks), and no equality. `univ-bench.owl` could not be fetched here either (the same host);
the tables are transcribed from it, and the answers below are what holds them to it.

## The shapes

[`shapes.ttl`](shapes.ttl) is one closed SHACL shape per class UBA generates a node as — University,
Department, ResearchGroup, FullProfessor, AssociateProfessor, AssistantProfessor, Lecturer,
UndergraduateStudent, GraduateStudent, Course, GraduateCourse, Publication — and the materialised
graph is typed by them in graphar-rdf's sense: every subject is a node of exactly one shape, every
predicate of a shape one column of one datatype or node kind, or a reference to one shape.

- **A node's shape is the class UBA generated it as**, its most specific generated class:
  [`shape_map`](src/lib.rs) states it per subject, and the generator writes it as
  `shape-map.txt` (ShapeMap, `<node>@<shape>`). A graduate student UBA also makes a teaching or
  research assistant (`_generateRaTa`, which adds the role to an existing student) stays a
  `GraduateStudent`: the role is a further class, not the class it was generated as.
- **`rdf:type` is a set column of IRIs.** After materialisation a node has its generated class and
  every class entailed for it. Each shape asks for its generated class (`sh:hasValue`) and bounds
  the set to the classes the rules can entail for it (`sh:in`), which is what tells two shapes
  apart — a `GraduateCourse` is also a `Course`, and fails `shape:Course`'s `sh:in`. So no shape
  fixes a class with `sh:maxCount 1` on `rdf:type`, and a subject cannot be typed by its class
  alone: the writers take the shape map (`formats/`: `Typing::Assume` with it, and
  `Typing::Validate` must agree; `tpf/gar-writer`).
- **A property whose objects span several shapes is a column of IRIs** (`sh:nodeKind sh:IRI`),
  not a reference, which names one shape:

  | predicate | of | its objects are nodes of |
  | --- | --- | --- |
  | `ub:teacherOf` | the four faculty shapes | Course, GraduateCourse |
  | `ub:advisor` | UndergraduateStudent, GraduateStudent | FullProfessor, AssociateProfessor, AssistantProfessor |
  | `ub:publicationAuthor` | Publication | the four faculty shapes, GraduateStudent |
  | `ub:member` (entailed) | Department | the faculty shapes, both student shapes |
  | `ub:hasAlumnus` (entailed) | University | the faculty shapes, GraduateStudent |
  | `ub:subOrganizationOf` | ResearchGroup | Department and, after the transitive closure, University |

  Every other object property is a reference: `takesCourse` (an undergraduate's to `Course`, a
  graduate's to `GraduateCourse`), `memberOf`, `worksFor` and `headOf` to `Department`, a
  department's `subOrganizationOf` to `University`, the degrees and `degreeFrom` to `University`,
  `teachingAssistantOf` to `Course`.
- Every literal column is `xsd:string`: UBA writes no typed literal.

graphar-rdf writes the graph without refusal, under the shape map and under its own SHACL
validation alike (`formats/` checks the two graphs are byte for byte the same), and reads it back
as exactly the triples written (`formats/` checks the sets are equal).

## The queries and their answers

[`queries.json`](queries.json) is the one definition every suite reads: the six accesses of
`formats/` re-expressed over UBA's data, and LUBM's 14 queries as their basic graph patterns, in
univ-bench's vocabulary with the constants of the original texts (`University0`, `Department0`,
`GraduateCourse0`, `AssistantProfessor0`, `AssociateProfessor0`). UBA writes no typed literal, so
`formats/`'s date range becomes a range on the lexical form of `ub:name` (`literal_range`).

At one university, `--answers` gives, against LUBM's published answers for LUBM(1,0):

| query | answer | LUBM |
| --- | ---: | ---: |
| Q1 | 4 | 4 |
| Q2 | 0 | 0 |
| Q3 | 6 | 6 |
| Q4 | 34 | 34 |
| Q5 | 719 | 719 |
| Q6 | 7,790 | 7,790 |
| Q7 | 67 | 67 |
| Q8 | 7,790 | 7,790 |
| Q9 | 208 | 208 |
| Q10 | 4 | 4 |
| Q11 | 224 | 224 |
| Q12 | 15 | 15 |
| Q13 | 1 | 1 |
| Q14 | 5,916 | 5,916 |

No mismatch. The suites count the same answers through every layout and engine (`formats/`: SPO,
VP, GAR, HDT, Zarr and Jelly for the accesses; `tpf/`: Comunica over TPF and GAR for all twenty),
and a run whose counts differ fails.
