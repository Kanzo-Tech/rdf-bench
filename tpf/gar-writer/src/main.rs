//! Writes `<dir>/data.nt` as Apache GraphAr under `<dir>/gar`, by graphar-rdf at the rev the
//! client's `@kanzo-tech/graphar` 0.1.0-alpha.2 is (`../client`), with `<dir>/shapes.ttl` and each
//! subject the shape `<dir>/shape-map.txt` gives it (ShapeMap: `<node>@<shape>` a line):
//!
//! ```sh
//! cargo run --release -- <dir>
//! ```
//!
//! `../client/src/write-gar.mjs` writes `lubm`'s graph through the package itself, whose writer
//! types each subject by the one class its shape fixes. `lubm-uba`'s shapes fix none: after the
//! entailments are materialised a node has several classes, `rdf:type` is a column, and a
//! `GraduateCourse` is also a `Course`. So its graph is written here, by the same graphar-rdf with
//! the shape map its generator states, Snappy and chunks of 2^16 rows as the package writes them.
//! Prints what was written as one line of JSON, as `write-gar.mjs` does.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::time::Instant;

use futures::executor::block_on;
use futures::stream;
use graphar_rdf::{Options, Subject, shapes, write};
use object_store::local::LocalFileSystem;
use oxrdf::{NamedOrBlankNode, Triple};
use parquet::basic::Compression;
use parquet::file::properties::WriterProperties;

fn main() {
    let dir = std::env::args().nth(1).expect("usage: gar-writer <dir>");
    let dir = Path::new(&dir);
    let read = |name: &str| {
        std::fs::read_to_string(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
    };
    let shapes = shapes::shacl::from_turtle(&read("shapes.ttl")).expect("the shapes");
    let label: HashMap<&str, &str> = shapes
        .schema()
        .vertices
        .iter()
        .map(|v| (v.shape.as_deref().expect("a shape"), v.label.as_str()))
        .collect();
    // ShapeMap's fixed associations, `<node>@<shape>`: each subject's type, by its shape's label.
    let unbracket = |t: &str| {
        t.trim()
            .trim_start_matches('<')
            .trim_end_matches('>')
            .to_owned()
    };
    let map: HashMap<String, String> = read("shape-map.txt")
        .lines()
        .map(|l| {
            let (node, shape) = l.split_once('@').expect("<node>@<shape>");
            let shape = unbracket(shape);
            let label = label
                .get(shape.as_str())
                .unwrap_or_else(|| panic!("no shape <{shape}> in shapes.ttl"));
            (unbracket(node), (*label).to_owned())
        })
        .collect();
    let bytes = std::fs::read(dir.join("data.nt")).expect("data.nt");
    let mut by_subject: BTreeMap<String, Vec<Triple>> = BTreeMap::new();
    for t in oxttl::NTriplesParser::new().for_slice(&bytes) {
        let t = t.expect("a triple");
        let NamedOrBlankNode::NamedNode(s) = &t.subject else {
            panic!("a blank node subject: {t}")
        };
        by_subject.entry(s.as_str().to_owned()).or_default().push(t);
    }
    let subjects: Vec<_> = by_subject
        .into_iter()
        .map(|(s, mut triples)| {
            triples.sort_by_key(ToString::to_string);
            triples.dedup();
            let label = map
                .get(s.as_str())
                .unwrap_or_else(|| panic!("<{s}> has no shape"))
                .clone();
            Ok(Subject { label, triples })
        })
        .collect();
    let out = dir.join("gar");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).expect("the GAR directory");
    let store = LocalFileSystem::new_with_prefix(&out).expect("a store");
    let options = Options {
        name: "lubm".to_owned(),
        chunk_size: 1 << 16,
        props: WriterProperties::builder()
            .set_compression(Compression::SNAPPY)
            .build(),
    };
    let start = Instant::now();
    let written = block_on(write(
        &store,
        &object_store::path::Path::from(""),
        &shapes,
        stream::iter(subjects),
        &options,
    ))
    .unwrap_or_else(|e| panic!("graphar-rdf refused the graph: {e}"));
    let seconds = start.elapsed().as_secs_f64();
    println!(
        "{}",
        serde_json::json!({
            "vertices": written.vertices,
            "edges": written.edges,
            "triples": written.triples,
            "seconds": seconds,
        })
    );
}
