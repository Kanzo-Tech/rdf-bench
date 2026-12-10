//! Writes an RDF graph and its closed shapes as GraphAr through graphar-rdf, and reads it back
//! through graphar-rdf's own reader:
//!
//! ```sh
//! cargo run --release -- <shapes.ttl | shapes.shex> <data.ttl | data.nt> <dir>
//! ```
//!
//! `<dir>/graph` is the graph (its tables, `mapping.ttl` and `mapping.r2rml.ttl`), and
//! `<dir>/graphar-rdf.nt` what graphar-rdf reads back from it. Each subject is typed by its class,
//! as graphar-rdf's `examples/write.rs` does, and a graph that does not conform is refused. Prints
//! one JSON object: the triples parsed, written and read back, and the seconds each step took.

use std::time::Instant;

use futures::executor::block_on;
use graphar_rdf::{Options, by_class, grouped, read, shapes, write};
use object_store::{local::LocalFileSystem, path::Path};
use oxttl::{NTriplesParser, NTriplesSerializer, TurtleParser};
use serde_json::json;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [shapes_file, data, dir] = args.as_slice() else {
        return Err("usage: roundtrip <shapes> <data> <dir>".into());
    };
    let shapes = match shapes_file.as_str() {
        f if f.ends_with(".shex") => shapes::shex::from_compact(&std::fs::read_to_string(f)?)?,
        f => shapes::shacl::from_turtle(&std::fs::read_to_string(f)?)?,
    };
    let bytes = std::fs::read(data)?;
    let triples: Vec<oxrdf::Triple> = if data.ends_with(".nt") {
        NTriplesParser::new()
            .for_slice(&bytes)
            .collect::<Result<_, _>>()?
    } else {
        TurtleParser::new()
            .for_slice(&bytes)
            .collect::<Result<_, _>>()?
    };
    let parsed = triples.len();
    let dir = std::path::Path::new(dir);
    let graph = dir.join("graph");
    let _ = std::fs::remove_dir_all(&graph);
    std::fs::create_dir_all(&graph)?;
    let store = LocalFileSystem::new_with_prefix(&graph)?;
    let root = Path::from("");

    let start = Instant::now();
    let written = block_on(write(
        &store,
        &root,
        &shapes,
        by_class(shapes.schema(), grouped(triples)),
        &Options::default(),
    ))?;
    let write_seconds = start.elapsed().as_secs_f64();

    let start = Instant::now();
    let back = block_on(read(&store, &root, &written.info, shapes.schema()))?;
    let read_seconds = start.elapsed().as_secs_f64();
    let mut nt = NTriplesSerializer::new().for_writer(std::io::BufWriter::new(
        std::fs::File::create(dir.join("graphar-rdf.nt"))?,
    ));
    for t in &back {
        nt.serialize_triple(t)?;
    }
    std::io::Write::flush(&mut nt.finish())?;

    println!(
        "{}",
        json!({
            "parsed": parsed,
            "written": written.triples,
            "read": back.len(),
            "write_seconds": write_seconds,
            "read_seconds": read_seconds,
            "vertices": written.vertices.iter().map(|(l, n)| json!({"type": l, "rows": n})).collect::<Vec<_>>(),
            "edges": written.edges.iter().map(|(l, n)| json!({"type": l, "edges": n})).collect::<Vec<_>>(),
        })
    );
    Ok(())
}
