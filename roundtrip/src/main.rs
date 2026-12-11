//! Writes an RDF graph and its closed shapes as GraphAr through graphar-rdf:
//!
//! ```sh
//! cargo run --release -- <shapes.ttl | shapes.shex> <data.ttl | data.nt> <dir> [typing]
//! ```
//!
//! `<dir>/graph` is the graph: its tables, `mapping.ttl` (RML-Core) and the shape document. The
//! writer assumes the producer's typing, and here the producer is the corpus, each of whose
//! subjects is made for the one shape that fixes its class: each subject is labelled with the
//! vertex type whose shape fixes the class of its `rdf:type`, as graphar-rdf's `examples/write.rs`
//! labels them from a file, the subjects in IRI order. A graph whose subjects carry no class
//! states its typing in `[typing]` instead: a line `<subject IRI> <vertex type>` per subject, the
//! producer's assumed typing written down, or a ShapeMap line `<subject IRI>@<shape IRI>` (as
//! `workloads/lubm-uba` writes its `shape-map.txt`), the vertex type that of the shape. A graph
//! that does not conform is refused.
//! Prints one JSON object: the triples parsed and written, and the seconds the write took.
//!
//! graphar v0.1.0-alpha.7 has no reader in Rust: a graph is read by the host's engine through
//! `@kanzo-tech/graphar/rdf` (`reader/read.mjs`), and by the RML processors through `mapping.ttl`.

use std::collections::BTreeMap;
use std::time::Instant;

use futures::executor::block_on;
use graphar_rdf::{Options, RDF_TYPE, Schema, Subject, shapes, write};
use object_store::{local::LocalFileSystem, path::Path};
use oxrdf::{NamedOrBlankNode, Term, Triple};
use oxttl::{NTriplesParser, TurtleParser};
use serde_json::json;

/// The vertex type of one subject's `triples`: the one whose shape fixes a class it has.
fn label(schema: &Schema, triples: &[Triple]) -> Result<String, String> {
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
        [label] => Ok(label.to_owned()),
        _ => Err(format!(
            "{}: its classes {classes:?} fix the types {types:?}, not one",
            triples[0].subject
        )),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (shapes_file, data, dir, typing) = match args.as_slice() {
        [s, d, o] => (s, d, o, None),
        [s, d, o, t] => (s, d, o, Some(t)),
        _ => return Err("usage: roundtrip <shapes> <data> <dir> [typing]".into()),
    };
    let shapes = match shapes_file.as_str() {
        f if f.ends_with(".shex") => shapes::shex::from_compact(&std::fs::read_to_string(f)?)?,
        f => shapes::shacl::from_turtle(&std::fs::read_to_string(f)?)?,
    };
    // Each shape's vertex type, by the shape's IRI: what a ShapeMap line names.
    let label_of: BTreeMap<&str, &str> = shapes
        .schema()
        .vertices
        .iter()
        .filter_map(|v| Some((v.shape.as_deref()?, v.label.as_str())))
        .collect();
    // The stated typing, subject IRI to vertex type, when the corpus gives one.
    let stated: Option<BTreeMap<String, String>> = match typing {
        None => None,
        Some(f) => Some(
            std::fs::read_to_string(f)?
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(|l| {
                    if let Some((s, shape)) = l.split_once("@<") {
                        let shape = shape.trim().trim_end_matches('>');
                        let t = label_of.get(shape).ok_or(format!("{f}: no shape <{shape}>"))?;
                        return Ok((s.trim().trim_matches(['<', '>']).to_owned(), (*t).to_owned()));
                    }
                    let (s, t) = l.split_once(char::is_whitespace).ok_or(format!("{f}: {l}"))?;
                    Ok((s.trim_matches(['<', '>']).to_owned(), t.trim().to_owned()))
                })
                .collect::<Result<_, String>>()?,
        ),
    };
    let bytes = std::fs::read(data)?;
    let triples: Vec<Triple> = if data.ends_with(".nt") {
        NTriplesParser::new()
            .for_slice(&bytes)
            .collect::<Result<_, _>>()?
    } else {
        TurtleParser::new()
            .for_slice(&bytes)
            .collect::<Result<_, _>>()?
    };
    let parsed = triples.len();
    // Each subject's triples together and distinct, the subjects in IRI order.
    let mut by_subject: BTreeMap<String, Vec<Triple>> = BTreeMap::new();
    for t in triples {
        let NamedOrBlankNode::NamedNode(s) = &t.subject else {
            return Err(format!("{t}: a blank-node subject").into());
        };
        by_subject.entry(s.as_str().to_owned()).or_default().push(t);
    }
    let subjects = by_subject
        .into_values()
        .map(|mut triples| {
            triples.sort_by_key(ToString::to_string);
            triples.dedup();
            let label = match &stated {
                None => label(shapes.schema(), &triples)?,
                Some(m) => {
                    let s = triples[0].subject.to_string();
                    m.get(s.trim_matches(['<', '>']))
                        .cloned()
                        .ok_or(format!("{s}: not in the stated typing"))?
                }
            };
            Ok(Subject { label, triples })
        })
        .collect::<Result<Vec<_>, String>>()?;

    let dir = std::path::Path::new(dir);
    let graph = dir.join("graph");
    let _ = std::fs::remove_dir_all(&graph);
    std::fs::create_dir_all(&graph)?;
    let store = LocalFileSystem::new_with_prefix(&graph)?;

    let start = Instant::now();
    let written = block_on(write(
        &store,
        &Path::from(""),
        &shapes,
        futures::stream::iter(subjects.into_iter().map(Ok)),
        &Options::default(),
    ))?;
    let write_seconds = start.elapsed().as_secs_f64();

    println!(
        "{}",
        json!({
            "parsed": parsed,
            "written": written.triples,
            "write_seconds": write_seconds,
            "vertices": written.vertices.iter().map(|(l, n)| json!({"type": l, "rows": n})).collect::<Vec<_>>(),
            "edges": written.edges.iter().map(|(l, n)| json!({"type": l, "edges": n})).collect::<Vec<_>>(),
        })
    );
    Ok(())
}
