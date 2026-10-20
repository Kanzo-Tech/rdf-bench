//! Writes one scale of the workload to a directory: `data.nt`, `shapes.ttl` and `csv/`.
//!
//! ```sh
//! cargo run --release -- <scale> <dir>
//! ```

use std::io::Write;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [scale, dir] = args.as_slice() else {
        eprintln!("usage: lubm <scale> <dir>");
        std::process::exit(2);
    };
    let scale: u32 = scale.parse().expect("a scale");
    let dir = std::path::Path::new(dir);
    std::fs::create_dir_all(dir).expect("the directory");
    let triples = lubm::generate(scale);
    let mut nt = oxttl::NTriplesSerializer::new().for_writer(std::io::BufWriter::new(
        std::fs::File::create(dir.join("data.nt")).expect("data.nt"),
    ));
    for t in &triples {
        nt.serialize_triple(t).expect("a triple");
    }
    nt.finish().flush().expect("data.nt");
    std::fs::write(dir.join("shapes.ttl"), lubm::SHAPES).expect("shapes.ttl");
    let held = lubm::tables(&triples, &dir.join("csv"));
    assert_eq!(held, triples.len(), "the CSV tables hold every triple");
    eprintln!(
        "{} triples at scale {scale} in {}",
        triples.len(),
        dir.display()
    );
}
