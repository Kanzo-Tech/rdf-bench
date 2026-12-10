//! Writes one scale of the workload to a directory: `data.nt` (UBA's triples with the entailments
//! materialised), `shapes.ttl` and `shape-map.txt`; with `--answers`, also counts every query of
//! `queries.json` and, at scale 1, holds the 14 to the answers LUBM publishes, failing on any
//! difference.
//!
//! ```sh
//! cargo run --release -- <universities> <dir> [--answers]
//! ```

use std::io::Write;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (scale, dir, answers) = match args.as_slice() {
        [scale, dir] => (scale, dir, false),
        [scale, dir, flag] if flag == "--answers" => (scale, dir, true),
        _ => {
            eprintln!("usage: lubm-uba <universities> <dir> [--answers]");
            std::process::exit(2);
        }
    };
    let scale: u32 = scale.parse().expect("a number of universities");
    let dir = std::path::Path::new(dir);
    std::fs::create_dir_all(dir).expect("the directory");
    let (triples, raw) = lubm_uba::data(scale);
    let mut nt = oxttl::NTriplesSerializer::new().for_writer(std::io::BufWriter::new(
        std::fs::File::create(dir.join("data.nt")).expect("data.nt"),
    ));
    for t in &triples {
        nt.serialize_triple(t).expect("a triple");
    }
    nt.finish().flush().expect("data.nt");
    std::fs::write(dir.join("shapes.ttl"), lubm_uba::SHAPES).expect("shapes.ttl");
    let map = lubm_uba::shape_map(&triples);
    std::fs::write(dir.join("shape-map.txt"), lubm_uba::shape_map_text(&map))
        .expect("shape-map.txt");
    eprintln!(
        "{} triples at scale {scale} ({raw} written by UBA, {} entailed), {} subjects, in {}",
        triples.len(),
        triples.len() - raw,
        map.len(),
        dir.display()
    );
    if !answers {
        return;
    }
    let ix = lubm_uba::Index::new(&triples);
    let mut wrong = Vec::new();
    for q in lubm_uba::queries() {
        let n = lubm_uba::answer(&ix, &q);
        let reference = q.lubm_answer_1.filter(|_| scale == 1);
        let mark = match reference {
            Some(r) if r == n => "= LUBM".to_owned(),
            Some(r) => {
                wrong.push(q.name.clone());
                format!("!= LUBM's {r}")
            }
            None => String::new(),
        };
        println!("{:<18} {n:>10} {mark}", q.name);
    }
    if !wrong.is_empty() {
        eprintln!("the answers differ from LUBM's: {}", wrong.join(", "));
        std::process::exit(1);
    }
}
