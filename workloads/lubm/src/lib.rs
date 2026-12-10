//! The synthetic dataset: universities in the shape of LUBM's (Guo, Pan and Heflin, 2005), with
//! the typed literals LUBM lacks (integers, dates, language-tagged labels), generated
//! deterministically from a scale.
//!
//! A scale is a number of universities; each has 15 departments, and each department 10
//! professors, 80 students, 20 courses and 30 publications. The graph conforms to [`SHAPES`] read
//! closed, which is the only graph graphar-rdf writes.
//!
//! The same graph is also [`tables`]: CSV for the engines that build RDF from tables.

use std::collections::BTreeMap;
use std::path::Path;

use graphar_rdf::{Cardinality, Object, Schema, Subject, shapes};
use oxrdf::{Literal, NamedNode, NamedOrBlankNode, Term, Triple};

const EX: &str = "http://lubm.example.org/";
const XSD: &str = "http://www.w3.org/2001/XMLSchema#";
const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
const RDFS_LABEL: &str = "http://www.w3.org/2000/01/rdf-schema#label";

/// The SHACL shapes of the dataset. A shape is a vertex type in graphar-rdf, and every subject
/// validates against exactly one: each shape fixes its class with a property shape on `rdf:type`
/// (`sh:hasValue` and `sh:maxCount 1`), which no other shape's subjects satisfy, and refers to
/// other shapes by `sh:node`, so a reference is an edge type. The shapes are named in their own
/// namespace by their class's local name, which names the vertex tables.
pub const SHAPES: &str = r#"@prefix sh: <http://www.w3.org/ns/shacl#> .
@prefix ub: <http://lubm.example.org/> .
@prefix shape: <http://lubm.example.org/shape/> .
@prefix rdf: <http://www.w3.org/1999/02/22-rdf-syntax-ns#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
@prefix xsd: <http://www.w3.org/2001/XMLSchema#> .

shape:University a sh:NodeShape ;
  sh:property [ sh:path rdf:type ; sh:hasValue ub:University ; sh:maxCount 1 ] ;
  sh:property [ sh:path ub:name ; sh:datatype xsd:string ; sh:maxCount 1 ] ;
  sh:property [ sh:path ub:founded ; sh:datatype xsd:integer ; sh:maxCount 1 ] .

shape:Department a sh:NodeShape ;
  sh:property [ sh:path rdf:type ; sh:hasValue ub:Department ; sh:maxCount 1 ] ;
  sh:property [ sh:path ub:name ; sh:datatype xsd:string ; sh:maxCount 1 ] ;
  sh:property [ sh:path ub:subOrganizationOf ; sh:node shape:University ; sh:maxCount 1 ] .

shape:Professor a sh:NodeShape ;
  sh:property [ sh:path rdf:type ; sh:hasValue ub:Professor ; sh:maxCount 1 ] ;
  sh:property [ sh:path ub:name ; sh:datatype xsd:string ; sh:maxCount 1 ] ;
  sh:property [ sh:path ub:emailAddress ; sh:datatype xsd:string ; sh:maxCount 1 ] ;
  sh:property [ sh:path ub:age ; sh:datatype xsd:integer ; sh:maxCount 1 ] ;
  sh:property [ sh:path ub:birthDate ; sh:datatype xsd:date ; sh:maxCount 1 ] ;
  sh:property [ sh:path ub:homepage ; sh:nodeKind sh:IRI ; sh:maxCount 1 ] ;
  sh:property [ sh:path rdfs:label ; sh:datatype rdf:langString ] ;
  sh:property [ sh:path ub:worksFor ; sh:node shape:Department ; sh:maxCount 1 ] ;
  sh:property [ sh:path ub:teacherOf ; sh:node shape:Course ] .

shape:Student a sh:NodeShape ;
  sh:property [ sh:path rdf:type ; sh:hasValue ub:Student ; sh:maxCount 1 ] ;
  sh:property [ sh:path ub:name ; sh:datatype xsd:string ; sh:maxCount 1 ] ;
  sh:property [ sh:path ub:emailAddress ; sh:datatype xsd:string ; sh:maxCount 1 ] ;
  sh:property [ sh:path ub:age ; sh:datatype xsd:integer ; sh:maxCount 1 ] ;
  sh:property [ sh:path ub:enrolled ; sh:datatype xsd:date ; sh:maxCount 1 ] ;
  sh:property [ sh:path ub:memberOf ; sh:node shape:Department ; sh:maxCount 1 ] ;
  sh:property [ sh:path ub:advisor ; sh:node shape:Professor ; sh:maxCount 1 ] ;
  sh:property [ sh:path ub:takesCourse ; sh:node shape:Course ] .

shape:Course a sh:NodeShape ;
  sh:property [ sh:path rdf:type ; sh:hasValue ub:Course ; sh:maxCount 1 ] ;
  sh:property [ sh:path ub:name ; sh:datatype xsd:string ; sh:maxCount 1 ] ;
  sh:property [ sh:path ub:credits ; sh:datatype xsd:integer ; sh:maxCount 1 ] ;
  sh:property [ sh:path rdfs:label ; sh:datatype rdf:langString ] .

shape:Publication a sh:NodeShape ;
  sh:property [ sh:path rdf:type ; sh:hasValue ub:Publication ; sh:maxCount 1 ] ;
  sh:property [ sh:path ub:title ; sh:datatype xsd:string ; sh:maxCount 1 ] ;
  sh:property [ sh:path ub:publicationDate ; sh:datatype xsd:date ; sh:maxCount 1 ] ;
  sh:property [ sh:path ub:publicationAuthor ; sh:node shape:Professor ] .
"#;

/// SplitMix64: a small, fixed, portable generator, so a scale is the same graph everywhere.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

struct Out(Vec<Triple>);

impl Out {
    fn iri(&mut self, s: &str, p: &str, o: &str) {
        self.0.push(Triple::new(n(s), n(p), n(o)));
    }
    fn lit(&mut self, s: &str, p: &str, o: Literal) {
        self.0.push(Triple::new(n(s), n(p), o));
    }
}

fn n(iri: &str) -> NamedNode {
    NamedNode::new_unchecked(iri)
}

fn typed(value: impl ToString, local: &str) -> Literal {
    Literal::new_typed_literal(value.to_string(), n(&format!("{XSD}{local}")))
}

fn date(rng: &mut Rng, from: i64, span: u64) -> Literal {
    let y = from + rng.below(span) as i64;
    let m = 1 + rng.below(12);
    let d = 1 + rng.below(28);
    typed(format!("{y:04}-{m:02}-{d:02}"), "date")
}

/// **`triples` as graphar-rdf's writer takes them**: each run of triples with one subject a
/// [`Subject`], typed by the vertex type whose shape fixes the class of its `rdf:type`. The
/// generator is the producer and makes every subject for exactly one shape, the one that fixes its
/// class, so this states the typing it made, which the writer assumes. A subject whose classes fix
/// no type, or more than one, is a defect of the generator, and panics. `triples` must hold each
/// subject's triples together, as [`universities`] and [`generate`] give them.
pub fn subjects<'a>(
    schema: &'a Schema,
    triples: impl IntoIterator<Item = Triple> + 'a,
) -> impl Iterator<Item = Subject> + 'a {
    let mut triples = triples.into_iter().peekable();
    std::iter::from_fn(move || {
        let first = triples.next()?;
        let mut run = vec![first];
        while let Some(t) = triples.next_if(|t| t.subject == run[0].subject) {
            run.push(t);
        }
        Some(Subject {
            label: label(schema, &run).to_owned(),
            triples: run,
        })
    })
}

/// The vertex type of one subject's `triples`: the one whose shape fixes a class it has.
pub fn label<'a>(schema: &'a Schema, triples: &[Triple]) -> &'a str {
    let classes: Vec<&str> = triples
        .iter()
        .filter(|t| t.predicate.as_str() == RDF_TYPE)
        .filter_map(|t| match &t.object {
            Term::NamedNode(c) => Some(c.as_str()),
            _ => None,
        })
        .collect();
    let types: Vec<&str> = schema
        .vertices
        .iter()
        .filter(|v| v.class.as_deref().is_some_and(|c| classes.contains(&c)))
        .map(|v| v.label.as_str())
        .collect();
    match types[..] {
        [label] => label,
        _ => panic!(
            "{}: its classes {classes:?} fix the types {types:?}, not one",
            triples[0].subject
        ),
    }
}

/// The triples of `universities` universities.
pub fn generate(universities: u32) -> Vec<Triple> {
    self::universities(universities).flatten().collect()
}

/// The triples of `universities` universities, one university at a time: [`generate`]'s
/// triples in [`generate`]'s order, for a reader that streams them rather than holding them.
/// A university's subjects are all its own, so each one's triples come together.
pub fn universities(universities: u32) -> impl Iterator<Item = Vec<Triple>> {
    let mut rng = Rng(0x5eed_0f9a_aba5);
    (0..universities).map(move |u| university(u, &mut rng))
}

fn university(u: u32, rng: &mut Rng) -> Vec<Triple> {
    let mut out = Out(Vec::new());
    let ex = |local: &str| format!("{EX}{local}");
    let (ty, label) = (RDF_TYPE, RDFS_LABEL);
    let uni = format!("{EX}University{u}");
    out.iri(&uni, ty, &ex("University"));
    out.lit(
        &uni,
        &ex("name"),
        Literal::new_simple_literal(format!("University {u}")),
    );
    out.lit(
        &uni,
        &ex("founded"),
        typed(1500 + rng.below(500), "integer"),
    );
    for d in 0..15 {
        let dept = format!("{uni}/Department{d}");
        out.iri(&dept, ty, &ex("Department"));
        out.lit(
            &dept,
            &ex("name"),
            Literal::new_simple_literal(format!("Department {d} of University {u}")),
        );
        out.iri(&dept, &ex("subOrganizationOf"), &uni);
        let courses: Vec<String> = (0..20).map(|c| format!("{dept}/Course{c}")).collect();
        for (c, course) in courses.iter().enumerate() {
            out.iri(course, ty, &ex("Course"));
            out.lit(
                course,
                &ex("name"),
                Literal::new_simple_literal(format!("Course {c}")),
            );
            out.lit(course, &ex("credits"), typed(1 + rng.below(10), "integer"));
            out.lit(
                course,
                label,
                Literal::new_language_tagged_literal_unchecked(format!("Course {c}"), "en"),
            );
            out.lit(
                course,
                label,
                Literal::new_language_tagged_literal_unchecked(format!("Asignatura {c}"), "es"),
            );
        }
        let profs: Vec<String> = (0..10).map(|p| format!("{dept}/Professor{p}")).collect();
        for (p, prof) in profs.iter().enumerate() {
            out.iri(prof, ty, &ex("Professor"));
            out.lit(
                prof,
                &ex("name"),
                Literal::new_simple_literal(format!("Professor {p} of {d}.{u}")),
            );
            out.lit(
                prof,
                &ex("emailAddress"),
                Literal::new_simple_literal(format!("p{p}.d{d}@u{u}.example.org")),
            );
            out.lit(prof, &ex("age"), typed(30 + rng.below(40), "integer"));
            out.lit(prof, &ex("birthDate"), date(rng, 1950, 40));
            out.iri(
                prof,
                &ex("homepage"),
                &format!("http://www.u{u}.example.org/d{d}/p{p}"),
            );
            out.lit(
                prof,
                label,
                Literal::new_language_tagged_literal_unchecked(format!("Prof. {p}"), "en"),
            );
            out.iri(prof, &ex("worksFor"), &dept);
            for _ in 0..2 {
                out.iri(prof, &ex("teacherOf"), &courses[rng.below(20) as usize]);
            }
        }
        for s in 0..80 {
            let student = format!("{dept}/Student{s}");
            out.iri(&student, ty, &ex("Student"));
            out.lit(
                &student,
                &ex("name"),
                Literal::new_simple_literal(format!("Student {s} of {d}.{u}")),
            );
            out.lit(
                &student,
                &ex("emailAddress"),
                Literal::new_simple_literal(format!("s{s}.d{d}@u{u}.example.org")),
            );
            out.lit(&student, &ex("age"), typed(18 + rng.below(12), "integer"));
            out.lit(&student, &ex("enrolled"), date(rng, 2010, 15));
            out.iri(&student, &ex("memberOf"), &dept);
            out.iri(&student, &ex("advisor"), &profs[rng.below(10) as usize]);
            for _ in 0..(2 + rng.below(3)) {
                out.iri(
                    &student,
                    &ex("takesCourse"),
                    &courses[rng.below(20) as usize],
                );
            }
        }
        for p in 0..30 {
            let publication = format!("{dept}/Publication{p}");
            out.iri(&publication, ty, &ex("Publication"));
            out.lit(
                &publication,
                &ex("title"),
                Literal::new_simple_literal(format!("On topic {} ({p})", rng.below(1000))),
            );
            out.lit(&publication, &ex("publicationDate"), date(rng, 1990, 35));
            for _ in 0..(1 + rng.below(3)) {
                out.iri(
                    &publication,
                    &ex("publicationAuthor"),
                    &profs[rng.below(10) as usize],
                );
            }
        }
    }
    // A graph is a set: a course drawn twice for one student is one triple, and a triple's
    // subject is in one university.
    let mut seen = std::collections::HashSet::new();
    out.0.retain(|t| seen.insert(t.clone()));
    out.0
}

/// The graph as CSV tables, written under `dir`, derived from the triples and [`SHAPES`] as
/// graphar-rdf reads them, so every engine is handed the same rows:
///
/// - `{Type}.csv` per vertex type: `id`, the subject's IRI, then a column per single-valued
///   property, an IRI or a literal's lexical form, and for a language-tagged string `{column}`
///   and `{column}_lang`; empty for none.
/// - `{Type}_{name}.csv` per set-valued property and per edge type: `id`, `value`, and `lang`
///   for a language-tagged string; a row per triple.
///
/// Types, columns and names are graphar-rdf's. Returns the number of triples the tables hold: a
/// row's `rdf:type`, each non-empty cell, and each row of a set or an edge table.
///
/// # Panics
/// When a file cannot be written.
pub fn tables(triples: &[Triple], dir: &Path) -> usize {
    let schema = schema();
    std::fs::create_dir_all(dir).expect("the CSV directory");
    let mut about: BTreeMap<&str, Vec<&Triple>> = BTreeMap::new();
    for t in triples {
        if let NamedOrBlankNode::NamedNode(s) = &t.subject {
            about.entry(s.as_str()).or_default().push(t);
        }
    }
    let class_of = |ts: &[&Triple]| {
        ts.iter().find_map(|t| match &t.object {
            Term::NamedNode(c) if t.predicate.as_str() == RDF_TYPE => Some(c.as_str().to_owned()),
            _ => None,
        })
    };
    let mut held = 0;
    let writer =
        |name: &str| csv::Writer::from_path(dir.join(format!("{name}.csv"))).expect("a CSV file");
    for v in &schema.vertices {
        let mut table = writer(&v.label);
        let mut links: Vec<(&graphar_rdf::Column, csv::Writer<std::fs::File>)> = Vec::new();
        let mut header = vec!["id".to_owned()];
        for c in &v.columns {
            match (c.cardinality, &c.object) {
                (Cardinality::Single, Object::LangString) => {
                    header.extend([c.name.clone(), format!("{}_lang", c.name)]);
                }
                (Cardinality::Single, _) => header.push(c.name.clone()),
                (Cardinality::Set, o) => {
                    let mut w = writer(&format!("{}_{}", v.label, c.name));
                    let mut h = vec!["id", "value"];
                    if *o == Object::LangString {
                        h.push("lang");
                    }
                    w.write_record(h).expect("a header");
                    links.push((c, w));
                }
            }
        }
        let mut edges: Vec<(&str, csv::Writer<std::fs::File>)> = schema
            .edges
            .iter()
            .filter(|e| e.source == v.label)
            .map(|e| {
                let mut w = writer(&format!("{}_{}", v.label, e.label));
                w.write_record(["id", "value"]).expect("a header");
                (e.predicate.as_str(), w)
            })
            .collect();
        table.write_record(&header).expect("a header");
        for (subject, ts) in &about {
            if class_of(ts) != v.class {
                continue;
            }
            let mut row = vec![(*subject).to_owned()];
            held += 1;
            for c in &v.columns {
                if c.cardinality != Cardinality::Single {
                    continue;
                }
                let (value, lang) = objects(ts, &c.predicate)
                    .next()
                    .map_or((String::new(), String::new()), cells);
                held += usize::from(!value.is_empty());
                row.push(value);
                if c.object == Object::LangString {
                    row.push(lang);
                }
            }
            table.write_record(&row).expect("a row");
            for (c, w) in &mut links {
                for o in objects(ts, &c.predicate) {
                    let (value, lang) = cells(o);
                    held += 1;
                    if c.object == Object::LangString {
                        w.write_record([*subject, &value, &lang]).expect("a row");
                    } else {
                        w.write_record([*subject, &value]).expect("a row");
                    }
                }
            }
            for (p, w) in &mut edges {
                for o in objects(ts, p) {
                    w.write_record([*subject, &cells(o).0]).expect("a row");
                    held += 1;
                }
            }
        }
    }
    held
}

/// The objects of `predicate` among `ts`.
fn objects<'a>(ts: &'a [&'a Triple], predicate: &'a str) -> impl Iterator<Item = &'a Term> + 'a {
    ts.iter()
        .filter(move |t| t.predicate.as_str() == predicate)
        .map(|t| &t.object)
}

/// A term's text and language tag: an IRI as itself, a literal as its lexical form.
fn cells(term: &Term) -> (String, String) {
    match term {
        Term::NamedNode(n) => (n.as_str().to_owned(), String::new()),
        Term::Literal(l) => (
            l.value().to_owned(),
            l.language().unwrap_or_default().to_owned(),
        ),
        other => (other.to_string(), String::new()),
    }
}

/// The schema the shapes give, as graphar-rdf reads them.
///
/// # Panics
/// Never: the shapes are this crate's.
#[must_use]
pub fn schema() -> Schema {
    shapes::shacl::from_turtle(SHAPES)
        .expect("the shapes")
        .schema()
        .clone()
}
