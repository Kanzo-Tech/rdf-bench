//! The same triples written eight ways, each timed and measured on disk.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow_array::{ArrayRef, RecordBatch, StringArray};
use futures::executor::block_on;
use graphar_rdf::{Options, Schema, Subject, shapes, write};
use object_store::local::LocalFileSystem;
use oxrdf::{NamedOrBlankNode, Term, Triple};
use oxttl::NTriplesSerializer;
use parquet::arrow::ArrowWriter;
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::properties::WriterProperties;
use serde_json::{Value, json};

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
    /// Every run behind each median of `write_seconds`.
    pub write_each: Value,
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

fn write_gar(dir: &Path, shapes: &shapes::Shapes, subjects: Vec<Subject>) -> graphar_rdf::Written {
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
        shapes,
        futures::stream::iter(subjects.into_iter().map(Ok)),
        &options,
    ))
    .expect("GAR written")
}

/// Writes `triples` as N-Triples, gzipped N-Triples, HDT, SPO, VP, GAR, Zarr and Jelly under
/// `dir`. GAR's subjects are each typed as the workload's generator made them
/// ([`Workload::subjects`]), the typing graphar-rdf's writer assumes; [`crate::queries`] holds its
/// RDF reading to the triples written.
pub fn write_all(dir: &Path, workload: Workload, triples: &[Triple], runs: usize) -> Written {
    let shapes = shapes::shacl::from_turtle(workload.shapes()).expect("the shapes");
    let nt = dir.join("data.nt");
    let mut out =
        NTriplesSerializer::new().for_writer(BufWriter::new(File::create(&nt).expect("NT")));
    for t in triples {
        out.serialize_triple(t).expect("a triple");
    }
    out.finish().into_inner().expect("flushed");

    let nt_gz = dir.join("data.nt.gz");
    let (gz_each, ()) = crate::timed_runs(runs, || {
        let mut gz = flate2::write::GzEncoder::new(
            BufWriter::new(File::create(&nt_gz).expect("NT.gz")),
            flate2::Compression::default(),
        );
        gz.write_all(&std::fs::read(&nt).expect("NT"))
            .expect("gzipped");
        gz.finish().expect("finished").flush().expect("flushed");
    });

    let hdt = dir.join("data.hdt");
    let (hdt_each, ()) = crate::timed_runs(runs, || {
        let h = hdt::Hdt::read_nt(&nt).expect("HDT from N-Triples");
        let mut w = BufWriter::new(File::create(&hdt).expect("HDT"));
        h.write(&mut w).expect("HDT written");
        w.flush().expect("flushed");
    });

    let spo = dir.join("spo.parquet");
    let (spo_each, ()) = crate::timed_runs(runs, || write_spo(&spo, triples));

    let vp_dir = dir.join("vp");
    let (vp_each, vp) = crate::timed_runs(runs, || write_vp(&vp_dir, triples));

    let gar = dir.join("gar");
    let subjects = workload.subjects(triples, shapes.schema());
    // The subjects are typed and grouped once, outside the timing: the typing is the producer's.
    let (gar_each, summary) =
        crate::timed_runs(runs, || write_gar(&gar, &shapes, subjects.clone()));

    let zarr = dir.join("zarr");
    let (zarr_each, ()) = crate::timed_runs(runs, || crate::zarr::write(&zarr, triples));

    let [
        gz_seconds,
        hdt_seconds,
        spo_seconds,
        vp_seconds,
        gar_seconds,
        zarr_seconds,
    ] = [
        &gz_each, &hdt_each, &spo_each, &vp_each, &gar_each, &zarr_each,
    ]
    .map(|t| crate::median(t));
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
            "zarr": zarr_seconds,
            "jelly": jelly.write_seconds,
        }),
        write_each: json!({
            "nt_gz": gz_each,
            "hdt": hdt_each,
            "spo": spo_each,
            "vp": vp_each,
            "gar": gar_each,
            "zarr": zarr_each,
        }),
        jelly,
    }
}
