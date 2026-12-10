//! The scaling suite: the LUBM graph written as GraphAr as it streams in, at growing scales, and
//! read back with more and more threads, measured into `results/scaling.json`:
//!
//! ```sh
//! cargo run --release -- [--scales 1,10,60,240] [--threads 1,2,4] [--runs 3] [--work DIR] [--out ../results/scaling.json]
//! ```
//!
//! **Writing.** At each scale the triples are generated a university at a time and handed to
//! `graphar_rdf::write` as a stream of subjects, each typed by its class as the generator made it, so neither the
//! generator nor the writer ever holds the graph's triples. Each write runs in a process of its
//! own, so its peak resident memory is its own, and two baselines run the same way: the generator
//! alone, streaming its triples to nowhere, and the triples held at once, as a writer that is
//! handed a graph needs them.
//!
//! **Reading.** At the largest scale, DuckDB reads the tables with each number of threads, and
//! three queries are timed: a scan that groups the students by year of enrolment and age, the
//! two-hop join of every student's department with the courses they take, and the two hops from
//! one student to the professors who teach its courses. The answers must agree at every number
//! of threads, or the run fails.
//!
//! Every time is the median of `--runs` runs; a read query's after one unmeasured run.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use duckdb::Connection;
use futures::executor::block_on;
use graphar_rdf::{Options, shapes, write};
use object_store::local::LocalFileSystem;
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::properties::WriterProperties;
use serde_json::{Value, json};

/// The rows of a chunk, as the formats suite writes them.
const CHUNK_SIZE: u64 = 1 << 16;

const UB: &str = "http://lubm.example.org/";

struct Args {
    scales: Vec<u32>,
    threads: Vec<usize>,
    runs: usize,
    work: PathBuf,
    out: PathBuf,
}

fn list<T: std::str::FromStr>(value: &str) -> Vec<T> {
    value
        .split(',')
        .map(|s| s.parse().ok().expect("a number"))
        .collect()
}

fn args(rest: impl Iterator<Item = String>) -> Args {
    let mut a = Args {
        scales: vec![1, 10, 60, 240],
        threads: vec![1, 2, 4],
        runs: 3,
        work: std::env::temp_dir().join("rdf-bench-scaling"),
        out: PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../results/scaling.json"
        )),
    };
    let mut it = rest;
    while let Some(flag) = it.next() {
        let value = it.next().unwrap_or_else(|| panic!("{flag} needs a value"));
        match flag.as_str() {
            "--scales" => a.scales = list(&value),
            "--threads" => a.threads = list(&value),
            "--runs" => a.runs = value.parse().expect("a number of runs"),
            "--work" => a.work = PathBuf::from(value),
            "--out" => a.out = PathBuf::from(value),
            other => panic!("unknown flag {other}"),
        }
    }
    a
}

/// This process's peak resident memory, in bytes.
fn peak_rss() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix("VmHWM:"))
        .and_then(|l| l.trim().trim_end_matches(" kB").parse::<u64>().ok())
        .map_or(0, |kb| kb * 1024)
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

/// A child's work, in this process, answered as one JSON object on standard output.
fn child(mode: &str, scale: u32, dir: Option<&str>) {
    let start = Instant::now();
    let triples = match mode {
        // The generator alone: every triple made, and dropped.
        "generate" => lubm::universities(scale).map(|u| u.len() as u64).sum(),
        // Every triple held at once.
        "hold" => lubm::generate(scale).len() as u64,
        // The graph written as its triples stream in.
        "write" => {
            let dir = Path::new(dir.expect("a directory"));
            let _ = std::fs::remove_dir_all(dir);
            std::fs::create_dir_all(dir).expect("the GAR directory");
            let store = LocalFileSystem::new_with_prefix(dir).expect("a store");
            let shapes = shapes::shacl::from_turtle(lubm::SHAPES).expect("the shapes");
            let options = Options {
                name: "lubm".to_owned(),
                chunk_size: CHUNK_SIZE,
                props: WriterProperties::builder()
                    .set_compression(Compression::ZSTD(ZstdLevel::default()))
                    .build(),
            };
            // Each subject typed by its class, as the generator made it, one at a time.
            let subjects = lubm::subjects(shapes.schema(), lubm::universities(scale).flatten());
            let stream = futures::stream::iter(subjects.map(Ok));
            block_on(write(
                &store,
                &object_store::path::Path::from(""),
                &shapes,
                stream,
                &options,
            ))
            .expect("GAR written")
            .triples
        }
        other => panic!("unknown mode {other}"),
    };
    let seconds = start.elapsed().as_secs_f64();
    println!(
        "{}",
        json!({"seconds": seconds, "triples": triples, "peak_rss_bytes": peak_rss()})
    );
}

/// Runs a child `runs` times: the median of its seconds and of its peak memory, and its count.
fn measured(mode: &str, scale: u32, dir: &Path, runs: usize) -> Value {
    let mut seconds = Vec::new();
    let mut peaks = Vec::new();
    let mut triples = None;
    for _ in 0..runs.max(1) {
        let out = Command::new(std::env::current_exe().expect("this program"))
            .args([mode, &scale.to_string()])
            .arg(dir)
            .output()
            .expect("a child");
        assert!(
            out.status.success(),
            "{mode} at scale {scale}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let v: Value = serde_json::from_slice(&out.stdout).expect("the child's JSON");
        seconds.push(v["seconds"].as_f64().expect("seconds"));
        peaks.push(v["peak_rss_bytes"].as_u64().expect("peak"));
        let n = v["triples"].as_u64().expect("triples");
        assert!(triples.is_none_or(|t| t == n), "{mode}: the runs disagree");
        triples = Some(n);
    }
    seconds.sort_by(f64::total_cmp);
    peaks.sort_unstable();
    json!({
        "seconds": seconds[seconds.len() / 2],
        "peak_rss_bytes": peaks[peaks.len() / 2],
        "triples": triples,
    })
}

/// The median of `runs` timings of `f` after one unmeasured run, and `f`'s last result.
fn timed<T>(runs: usize, mut f: impl FnMut() -> T) -> (f64, T) {
    let mut last = f();
    let mut times = Vec::with_capacity(runs);
    for _ in 0..runs.max(1) {
        let start = Instant::now();
        last = f();
        times.push(start.elapsed().as_secs_f64());
    }
    times.sort_by(f64::total_cmp);
    (times[times.len() / 2], last)
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// GAR's vertex and edge tables as DuckDB views over their chunks.
fn views(dir: &Path) -> String {
    let shapes = shapes::shacl::from_turtle(lubm::SHAPES).expect("the shapes");
    let schema = shapes.schema();
    let glob = |p: String| {
        format!(
            "'{}'",
            dir.join(p).display().to_string().replace('\'', "''")
        )
    };
    let mut sql = String::new();
    for v in &schema.vertices {
        sql.push_str(&format!(
            "CREATE VIEW {} AS SELECT * FROM read_parquet({});\n",
            quoted(&v.label),
            glob(format!("vertex/{}/properties/chunk*", v.label))
        ));
    }
    for e in &schema.edges {
        sql.push_str(&format!(
            "CREATE VIEW {} AS SELECT * FROM read_parquet({});\n",
            quoted(&e.triple()),
            glob(format!(
                "edge/{}/ordered_by_source/adj_list/part*/chunk*",
                e.triple()
            ))
        ));
    }
    sql
}

/// The three read queries, each answering one number.
fn queries() -> Vec<(&'static str, String)> {
    let student = format!("{UB}University0/Department0/Student7");
    vec![
        (
            "scan_group",
            "SELECT count(*) FROM (SELECT year(\"enrolled\"), \"age\", count(*) \
             FROM \"Student\" GROUP BY ALL)"
                .to_owned(),
        ),
        (
            "two_hop_all",
            "SELECT sum(n) FROM (SELECT m.\"_graphArDstIndex\" AS dept, \
             count(DISTINCT t.\"_graphArDstIndex\") AS n \
             FROM \"Student_memberOf_Department\" m \
             JOIN \"Student_takesCourse_Course\" t ON m.\"_graphArSrcIndex\" = t.\"_graphArSrcIndex\" \
             GROUP BY dept)"
                .to_owned(),
        ),
        (
            "two_hop_one",
            format!(
                "SELECT count(DISTINCT p.\"_graphArSrcIndex\") FROM \"Student\" s \
                 JOIN \"Student_takesCourse_Course\" t ON t.\"_graphArSrcIndex\" = s.\"_graphArVertexIndex\" \
                 JOIN \"Professor_teacherOf_Course\" p ON p.\"_graphArDstIndex\" = t.\"_graphArDstIndex\" \
                 WHERE s.subject = '{student}'"
            ),
        ),
    ]
}

fn command(cmd: &str, args: &[&str]) -> String {
    Command::new(cmd)
        .args(args)
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default()
}

fn host() -> Value {
    let cpuinfo = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let cpu = cpuinfo
        .lines()
        .find_map(|l| l.strip_prefix("model name"))
        .map(|l| l.trim_start_matches([' ', '\t', ':']).to_owned());
    let memory = std::fs::read_to_string("/proc/meminfo")
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix("MemTotal:"))
        .and_then(|l| l.trim().trim_end_matches(" kB").parse::<f64>().ok())
        .map(|kb| (kb / 1024.0 / 1024.0 * 10.0).round() / 10.0);
    json!({
        "cpu": cpu,
        "cores": std::thread::available_parallelism().map(|n| n.get()).ok(),
        "memory_gib": memory,
        "os": command("uname", &["-sr"]),
    })
}

/// The graphar this suite pins in its manifest, as `Kanzo-Tech/graphar@<rev>`; `lubm` pins the
/// same rev for its tables.
fn graphar() -> String {
    include_str!("../Cargo.toml")
        .lines()
        .find(|l| l.starts_with("graphar-rdf"))
        .and_then(|l| l.split("rev = \"").nth(1))
        .and_then(|l| l.split('"').next())
        .map(|rev| format!("Kanzo-Tech/graphar@{rev}"))
        .unwrap_or_default()
}

fn main() {
    let mut argv = std::env::args().skip(1).peekable();
    if let Some(mode) = argv.peek().filter(|m| !m.starts_with("--")).cloned() {
        let rest: Vec<String> = argv.skip(1).collect();
        let scale = rest[0].parse().expect("a scale");
        child(&mode, scale, rest.get(1).map(String::as_str));
        return;
    }
    let a = args(argv);
    std::fs::create_dir_all(&a.work).expect("the work directory");

    let mut writes = Vec::new();
    let mut largest = None;
    for &scale in &a.scales {
        let dir = a.work.join(format!("lubm-{scale}"));
        eprintln!("scale {scale}: writing");
        let generate = measured("generate", scale, &dir, a.runs);
        let hold = measured("hold", scale, &dir, 1);
        let write = measured("write", scale, &dir, a.runs);
        assert_eq!(
            write["triples"], hold["triples"],
            "the writer writes every triple"
        );
        writes.push(json!({
            "workload": "lubm",
            "scale": scale,
            "triples": write["triples"],
            "gar_bytes": size(&dir),
            "write": write,
            "generate": generate,
            "hold": {"peak_rss_bytes": hold["peak_rss_bytes"]},
        }));
        if let Some((_, previous)) = largest.replace((scale, dir)) {
            std::fs::remove_dir_all(previous).expect("removed");
        }
    }

    let (scale, dir) = largest.expect("a scale");
    eprintln!("scale {scale}: reading");
    let setup = views(&dir);
    let mut reads = serde_json::Map::new();
    for (name, sql) in queries() {
        let mut by_threads = serde_json::Map::new();
        let mut answer = None;
        for &threads in &a.threads {
            let con = Connection::open_in_memory().expect("DuckDB");
            con.execute_batch(&format!("SET threads = {threads};\n{setup}"))
                .expect("the views");
            let (seconds, n) = timed(a.runs, || {
                con.query_row(&sql, [], |r| r.get::<_, i64>(0))
                    .unwrap_or_else(|e| panic!("{sql}: {e}"))
            });
            assert!(
                answer.is_none_or(|m| m == n),
                "{name}: {threads} threads answer {n}"
            );
            answer = Some(n);
            by_threads.insert(threads.to_string(), json!(seconds));
        }
        reads.insert(
            name.to_owned(),
            json!({"answer": answer, "seconds_by_threads": by_threads}),
        );
    }
    std::fs::remove_dir_all(&dir).expect("removed");

    let con = Connection::open_in_memory().expect("DuckDB");
    let duckdb: String = con
        .query_row("SELECT version()", [], |r| r.get(0))
        .expect("a version");
    let results = json!({
        "suite": "scaling",
        "generated_by": format!(
            "cargo run --release (in scaling/) --scales {} --threads {} --runs {}",
            a.scales.iter().map(u32::to_string).collect::<Vec<_>>().join(","),
            a.threads.iter().map(usize::to_string).collect::<Vec<_>>().join(","),
            a.runs
        ),
        "commit": command("git", &["rev-parse", "HEAD"]),
        "dirty": !command("git", &["status", "--porcelain", "--untracked-files=no"]).is_empty(),
        "date": command("date", &["-u", "+%Y-%m-%dT%H:%M:%SZ"]),
        "host": host(),
        "runs": a.runs,
        "gar_chunk_size": CHUNK_SIZE,
        "timing": "median of `runs` runs; each write and baseline in a process of its own, each read query after one unmeasured run",
        "versions": {
            "graphar": graphar(),
            "duckdb": duckdb,
            "parquet": "parquet 60 (Rust), zstd level 3",
        },
        "read_scale": scale,
        "workloads": writes,
        "reads": reads,
    });
    std::fs::write(
        &a.out,
        serde_json::to_string_pretty(&results).expect("JSON") + "\n",
    )
    .expect("the results file");
    eprintln!("wrote {}", a.out.display());
}
