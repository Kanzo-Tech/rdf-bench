//! The same triples written eight ways, each timed and measured on disk.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow_array::{ArrayRef, RecordBatch, StringArray};
use futures::executor::block_on;
use graphar_rdf::{Options, Schema, Typing, shapes, write};
use object_store::local::LocalFileSystem;
use oxrdf::{NamedOrBlankNode, Term, Triple};
use oxttl::NTriplesSerializer;
use parquet::arrow::ArrowWriter;
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::properties::WriterProperties;
use serde_json::{Value, json};

use crate::timed;
use crate::workload::Workload;

/// What [`write_all`] wrote, and where.
pub struct Written {
    pub triples: usize,
    pub schema: Schema,
    pub nt: PathBuf,
    pub hdt: PathBuf,
    pub spo: PathBuf,
    /// The vertical partitioning: a table per predicate.
    pub vp: Vec<Vp>,
    pub gar: PathBuf,
    pub gar_info: graphar_info::GraphInfo,
    pub zarr: PathBuf,
    pub jelly_file: PathBuf,
    /// What the Jelly harness measured, its accesses' times and counts among it.
    pub jelly: crate::jelly::Jelly,
    pub gar_summary: Value,
    pub sizes: Value,
    pub write_seconds: Value,
    /// The share of GAR's write under [`Typing::Validate`] spent typing, against
    /// [`Typing::Assume`]; `None` where Validate was not measured.
    pub validate_share: Option<f64>,
}

/// One table of the vertical partitioning: the predicate, its table's name and its file.
pub struct Vp {
    pub predicate: String,
    pub table: String,
    pub file: PathBuf,
}

/// The rows of a GAR chunk: 2^16, so that the largest tables of the larger scales are several
/// chunks.
pub const CHUNK_SIZE: u64 = 1 << 16;

/// Parquet's settings for GAR, SPO and VP alike: zstd, and the writer's default row groups.
pub fn props() -> WriterProperties {
    WriterProperties::builder()
        .set_compression(Compression::ZSTD(ZstdLevel::default()))
        .build()
}

fn size(path: &Path) -> u64 {
    if path.is_dir() {
        std::fs::read_dir(path)
            .expect("a directory")
            .map(|e| size(&e.expect("an entry").path()))
            .sum()
    } else {
        std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
    }
}

/// The number of files under `path`: a request each, to read them all from a bucket.
fn files(path: &Path) -> u64 {
    if path.is_dir() {
        std::fs::read_dir(path)
            .expect("a directory")
            .map(|e| files(&e.expect("an entry").path()))
            .sum()
    } else {
        u64::from(path.exists())
    }
}

/// The S/P/O row of a triple: subject, predicate and object as text, the object's datatype and
/// language; a blank node is `_:` and its label.
fn spo_row(t: &Triple) -> [Option<String>; 5] {
    let subject = match &t.subject {
        NamedOrBlankNode::NamedNode(n) => n.as_str().to_owned(),
        NamedOrBlankNode::BlankNode(b) => format!("_:{}", b.as_str()),
    };
    let (object, datatype, lang) = match &t.object {
        Term::NamedNode(n) => (n.as_str().to_owned(), None, None),
        Term::BlankNode(b) => (format!("_:{}", b.as_str()), None, None),
        Term::Literal(l) => (
            l.value().to_owned(),
            Some(l.datatype().as_str().to_owned()),
            l.language().map(str::to_owned),
        ),
        Term::Triple(_) => unreachable!("the workloads are RDF 1.1: no triple terms"),
    };
    [
        Some(subject),
        Some(t.predicate.as_str().to_owned()),
        Some(object),
        datatype,
        lang,
    ]
}

/// One Parquet file at `path` of text columns `names`, the rows sorted and distinct.
fn write_table<const N: usize>(path: &Path, names: [&str; N], mut rows: Vec<[Option<String>; N]>) {
    rows.sort();
    rows.dedup();
    let batch = RecordBatch::try_from_iter(names.iter().enumerate().map(|(i, n)| {
        let column: ArrayRef = Arc::new(
            rows.iter()
                .map(|r| r[i].as_deref())
                .collect::<StringArray>(),
        );
        (*n, column)
    }))
    .expect("a batch");
    let file = File::create(path).expect("a Parquet file");
    let mut writer = ArrowWriter::try_new(file, batch.schema(), Some(props())).expect("a writer");
    writer.write(&batch).expect("written");
    writer.close().expect("closed");
}

fn write_spo(path: &Path, triples: &[Triple]) {
    let names = ["subject", "predicate", "object", "datatype", "lang"];
    write_table(path, names, triples.iter().map(spo_row).collect());
}

/// The vertical partitioning of Abadi et al. (VLDB 2007), as S2RDF's VP tables are: a table per
/// predicate, `subject, object, datatype, lang` as SPO holds them, sorted by subject, one file
/// each under `dir`, named by the predicate's local name.
fn write_vp(dir: &Path, triples: &[Triple]) -> Vec<Vp> {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).expect("the VP directory");
    let mut by_predicate: std::collections::BTreeMap<String, Vec<[Option<String>; 4]>> =
        std::collections::BTreeMap::new();
    for t in triples {
        let [s, p, o, dt, lang] = spo_row(t);
        by_predicate
            .entry(p.expect("a predicate"))
            .or_default()
            .push([s, o, dt, lang]);
    }
    let mut taken = std::collections::HashSet::new();
    by_predicate
        .into_iter()
        .map(|(predicate, rows)| {
            let local: String = predicate
                .rsplit(['#', '/'])
                .find(|s| !s.is_empty())
                .unwrap_or("p")
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect();
            let table = (1..)
                .map(|n| match n {
                    1 => format!("vp_{local}"),
                    n => format!("vp_{local}_{n}"),
                })
                .find(|t| taken.insert(t.clone()))
                .expect("a free name");
            let file = dir.join(format!("{table}.parquet"));
            write_table(&file, ["subject", "object", "datatype", "lang"], rows);
            Vp {
                predicate,
                table,
                file,
            }
        })
        .collect()
}

/// The triples graphar-rdf reads back from the graph at `dir` through its mapping must be the
/// triples written, as a set: the round trip, here with every literal in its canonical form.
fn round_trip(dir: &Path, info: &graphar_info::GraphInfo, schema: &Schema, triples: &[Triple]) {
    let store = LocalFileSystem::new_with_prefix(dir).expect("a store");
    let read = block_on(graphar_rdf::read(
        &store,
        &object_store::path::Path::from(""),
        info,
        schema,
    ))
    .expect("GAR read back");
    let written: std::collections::HashSet<&Triple> = triples.iter().collect();
    let back: std::collections::HashSet<&Triple> = read.iter().collect();
    let missing: Vec<String> = written
        .difference(&back)
        .take(3)
        .map(|t| t.to_string())
        .collect();
    let extra: Vec<String> = back
        .difference(&written)
        .take(3)
        .map(|t| t.to_string())
        .collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "GAR does not read back as the triples written: missing {missing:?}, extra {extra:?}"
    );
}

fn write_gar(dir: &Path, typing: &Typing<'_>, triples: &[Triple]) -> graphar_rdf::Written {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).expect("the GAR directory");
    let store = LocalFileSystem::new_with_prefix(dir).expect("a store");
    let options = Options {
        name: "lubm".to_owned(),
        chunk_size: CHUNK_SIZE,
        props: props(),
    };
    block_on(write(
        &store,
        &object_store::path::Path::from(""),
        typing,
        triples.to_vec(),
        &options,
    ))
    .expect("GAR written")
}

/// Every file under `dir`, by its path relative to `dir`, and its bytes.
fn contents(dir: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).expect("a directory") {
            let path = e.expect("an entry").path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let bytes = std::fs::read(&path).expect("a file");
                out.insert(
                    path.strip_prefix(dir).expect("under dir").to_path_buf(),
                    bytes,
                );
            }
        }
    }
    out
}

/// Fails unless the graph written under [`Typing::Validate`] at `validated` is the one written
/// under [`Typing::Assume`] at `assumed`, byte for byte: every table, count file, information
/// file and mapping. Validate adds only the shapes document it validated against and names it in
/// the graph document's `extra_info`, so those two files are set aside.
fn same_graph(
    shapes_text: &str,
    (assumed, assumed_info): (&Path, &graphar_info::GraphInfo),
    (validated, validated_info): (&Path, &graphar_info::GraphInfo),
) {
    let graph = PathBuf::from("lubm.graph.yml");
    let shapes = PathBuf::from(graphar_rdf::SHACL_FILE);
    let (mut a, mut v) = (contents(assumed), contents(validated));
    assert!(!a.contains_key(&shapes), "Assume saves no shapes document");
    assert_eq!(
        v.remove(&shapes).as_deref(),
        Some(shapes_text.as_bytes()),
        "Validate saves the shapes as they were read"
    );
    let (ga, gv) = (
        a.remove(&graph).expect("graph"),
        v.remove(&graph).expect("graph"),
    );
    let keys =
        |m: &std::collections::BTreeMap<PathBuf, Vec<u8>>| m.keys().cloned().collect::<Vec<_>>();
    assert_eq!(
        keys(&a),
        keys(&v),
        "Validate and Assume write the same files"
    );
    for (path, bytes) in &a {
        assert!(
            bytes == &v[path],
            "{}: Validate and Assume differ",
            path.display()
        );
    }
    // The graph documents, as each write answered them, but for Validate's `shapes` entry.
    let mut info = validated_info.clone();
    info.extra_info
        .retain(|(k, _)| k != graphar_rdf::SHAPES_KEY);
    assert_eq!(&info, assumed_info, "the graph documents differ");
    assert!(
        ga != gv,
        "Validate names its shapes document in the graph document"
    );
}

/// Writes `triples` as N-Triples, gzipped N-Triples, HDT, SPO, VP, GAR, Zarr and Jelly under
/// `dir`. GAR is written twice when `validate`: under [`Typing::Assume`], the layout measured,
/// with the workload's shape map, and under [`Typing::Validate`], timed and compared with it; and
/// read back once, which must give the triples written.
pub fn write_all(
    dir: &Path,
    workload: Workload,
    triples: &[Triple],
    runs: usize,
    validate: bool,
) -> Written {
    let shapes = shapes::shacl::from_turtle(workload.shapes()).expect("the shapes");
    let nt = dir.join("data.nt");
    let mut out =
        NTriplesSerializer::new().for_writer(BufWriter::new(File::create(&nt).expect("NT")));
    for t in triples {
        out.serialize_triple(t).expect("a triple");
    }
    out.finish().into_inner().expect("flushed");

    let nt_gz = dir.join("data.nt.gz");
    let (gz_seconds, ()) = timed(runs, || {
        let mut gz = flate2::write::GzEncoder::new(
            BufWriter::new(File::create(&nt_gz).expect("NT.gz")),
            flate2::Compression::default(),
        );
        gz.write_all(&std::fs::read(&nt).expect("NT"))
            .expect("gzipped");
        gz.finish().expect("finished").flush().expect("flushed");
    });

    let hdt = dir.join("data.hdt");
    let (hdt_seconds, ()) = timed(runs, || {
        let h = hdt::Hdt::read_nt(&nt).expect("HDT from N-Triples");
        let mut w = BufWriter::new(File::create(&hdt).expect("HDT"));
        h.write(&mut w).expect("HDT written");
        w.flush().expect("flushed");
    });

    let spo = dir.join("spo.parquet");
    let (spo_seconds, ()) = timed(runs, || write_spo(&spo, triples));

    let vp_dir = dir.join("vp");
    let (vp_seconds, vp) = timed(runs, || write_vp(&vp_dir, triples));

    let gar = dir.join("gar");
    let shape_map = workload.shape_map(triples, shapes.schema());
    let assume = Typing::Assume(shapes.schema(), &shape_map);
    let (gar_seconds, summary) = timed(runs, || write_gar(&gar, &assume, triples));
    round_trip(&gar, &summary.info, shapes.schema(), triples);
    let gar_validate_seconds = validate.then(|| {
        let validated = dir.join("gar-validate");
        let (seconds, written) = timed(runs, || {
            write_gar(&validated, &Typing::Validate(&shapes), triples)
        });
        same_graph(
            workload.shapes(),
            (&gar, &summary.info),
            (&validated, &written.info),
        );
        assert_eq!(
            written.triples, summary.triples,
            "Validate and Assume write every triple"
        );
        std::fs::remove_dir_all(&validated).expect("removed");
        seconds
    });

    let zarr = dir.join("zarr");
    let (zarr_seconds, ()) = timed(runs, || crate::zarr::write(&zarr, triples));

    let jelly_file = dir.join("data.jelly");
    let queries = crate::queries::queries(workload);
    let accesses: Vec<_> = queries.iter().map(crate::queries::Query::jelly).collect();
    let jelly = crate::jelly::run(&nt, &jelly_file, runs, &accesses);
    assert_eq!(
        jelly.triples as u64, summary.triples,
        "Jelly decodes to every triple"
    );
    assert_eq!(
        jelly.bytes,
        size(&jelly_file),
        "the harness's size is the file's"
    );

    let sizes = json!({
        "nt": size(&nt),
        "nt_gz": size(&nt_gz),
        "hdt": size(&hdt),
        "spo": size(&spo),
        "vp": size(&vp_dir),
        "gar": size(&gar),
        "zarr": size(&zarr),
        "jelly": size(&jelly_file),
        "zarr_files": files(&zarr),
        "vp_files": files(&vp_dir),
        "gar_files": files(&gar),
        "gar_mapping_ttl": size(&gar.join(graphar_rdf::MAPPING_FILE)),
    });
    Written {
        triples: summary.triples as usize,
        gar_summary: json!({
            "vertices": summary.vertices.iter().map(|(l, n)| json!({"type": l, "rows": n})).collect::<Vec<_>>(),
            "edges": summary.edges.iter().map(|(l, n)| json!({"type": l, "edges": n})).collect::<Vec<_>>(),
        }),
        schema: shapes.schema().clone(),
        nt,
        hdt,
        spo,
        vp,
        gar,
        gar_info: summary.info.clone(),
        zarr,
        jelly_file,
        sizes,
        write_seconds: json!({
            "nt_gz": gz_seconds,
            "hdt": hdt_seconds,
            "spo": spo_seconds,
            "vp": vp_seconds,
            "gar": gar_seconds,
            "gar_validate": gar_validate_seconds,
            "zarr": zarr_seconds,
            "jelly": jelly.write_seconds,
        }),
        jelly,
        validate_share: gar_validate_seconds.map(|v| ((v - gar_seconds) / v).max(0.0)),
    }
}
