//! The formats suite: one RDF graph written and read eight ways, measured into
//! `results/formats.json`, the file the paper's `numbers.tex` copies from and from nowhere else:
//!
//! ```sh
//! cargo run --release -- [--workload lubm|lubm-uba] [--scales 1,10,60] [--validate-scales 1,10,60] [--runs 5] [--work DIR] [--out ../results/formats.json]
//! ```
//!
//! For each scale of the workload ([`workload`]: the synthetic `lubm`, or LUBM as UBA generates it
//! with its entailments materialised, `lubm-uba`) it writes the same triples eight ways —
//! N-Triples, N-Triples gzipped, HDT, an S/P/O Parquet table (SPO), its vertical partitioning, a
//! Parquet table per predicate (VP), GraphAr through `graphar-rdf`
//! (GAR), the Zarr layout of the earlier Zarr paper ([`zarr`]) and Jelly ([`jelly`]) — and records each one's size,
//! the time to write it (GAR's under both typings, the caller's shape map by class and rudof's
//! SHACL validator, and the share of the validated write spent typing), and six
//! accesses: the triples of one subject, of one predicate, of one predicate and object, a date
//! range, and the out- and in-neighbourhood of a vertex. Each access is timed on local files (GAR,
//! SPO and VP read by DuckDB, HDT by the `hdt` crate, Zarr by its layout's reader, Jelly by a full
//! decode in Jelly-JVM; N-Triples, which has no access path, by a full parse), and counted in requests and bytes over object storage,
//! cold ([`remote`]). Every layout's answer to every access is counted, and the counts must agree,
//! or the run fails.
//!
//! Every time is the median of `--runs` runs after one unmeasured run.

mod jelly;
mod layouts;
mod queries;
mod remote;
mod workload;
mod zarr;

use std::path::PathBuf;
use std::time::Instant;

use serde_json::{Value, json};

use crate::workload::Workload;

struct Args {
    workload: Workload,
    scales: Vec<u32>,
    /// The scales GAR is also written under `Typing::Validate` at: every scale unless given.
    validate_scales: Option<Vec<u32>>,
    runs: usize,
    work: PathBuf,
    out: PathBuf,
}

fn args() -> Args {
    let mut a = Args {
        workload: Workload::Lubm,
        scales: vec![1, 10, 60],
        validate_scales: None,
        runs: 5,
        work: std::env::temp_dir().join("rdf-bench-formats"),
        out: PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../results/formats.json"
        )),
    };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let value = it.next().unwrap_or_else(|| panic!("{flag} needs a value"));
        match flag.as_str() {
            "--workload" => a.workload = Workload::parse(&value),
            "--scales" => {
                a.scales = value
                    .split(',')
                    .map(|s| s.parse().expect("a scale"))
                    .collect()
            }
            "--validate-scales" => {
                a.validate_scales = Some(
                    value
                        .split(',')
                        .map(|s| s.parse().expect("a scale"))
                        .collect(),
                )
            }
            "--runs" => a.runs = value.parse().expect("a number of runs"),
            "--work" => a.work = PathBuf::from(value),
            "--out" => a.out = PathBuf::from(value),
            other => panic!("unknown flag {other}"),
        }
    }
    a
}

/// The median of `runs` timings of `f`, in seconds, after one unmeasured run; and `f`'s last
/// result.
pub fn timed<T>(runs: usize, mut f: impl FnMut() -> T) -> (f64, T) {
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

fn command(cmd: &str, args: &[&str]) -> String {
    std::process::Command::new(cmd)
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
        .map(|l| l.trim_start_matches([' ', '\t', ':']).to_owned())
        .or_else(|| Some(command("sysctl", &["-n", "machdep.cpu.brand_string"])).filter(|s| !s.is_empty()));
    let memory = std::fs::read_to_string("/proc/meminfo")
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix("MemTotal:"))
        .and_then(|l| l.trim().trim_end_matches(" kB").parse::<f64>().ok())
        .map(|kb| kb * 1024.0)
        .or_else(|| command("sysctl", &["-n", "hw.memsize"]).parse::<f64>().ok())
        .map(|b| (b / 1024.0 / 1024.0 / 1024.0 * 10.0).round() / 10.0);
    json!({
        "cpu": cpu,
        "cores": std::thread::available_parallelism().map(|n| n.get()).ok(),
        "memory_gib": memory,
        "os": command("uname", &["-sr"]),
    })
}

/// The graphar source the lockfile pins, as `Kanzo-Tech/graphar@<rev>`.
fn graphar() -> String {
    include_str!("../Cargo.lock")
        .lines()
        .find_map(|l| l.strip_prefix("source = \"git+https://github.com/Kanzo-Tech/graphar"))
        .and_then(|l| l.rsplit('#').next())
        .map(|rev| format!("Kanzo-Tech/graphar@{}", rev.trim_end_matches('"')))
        .unwrap_or_default()
}

fn main() {
    let a = args();
    std::fs::create_dir_all(&a.work).expect("the work directory");
    let mut workloads = Vec::new();
    let mut java = String::new();
    for &scale in &a.scales {
        eprintln!("scale {scale}: generating {}", a.workload.name());
        let (triples, generated) = a.workload.triples(scale);
        let dir = a.work.join(format!("{}-{scale}", a.workload.name()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("the dataset directory");
        let validate = a
            .validate_scales
            .as_ref()
            .is_none_or(|v| v.contains(&scale));
        let written = layouts::write_all(&dir, a.workload, &triples, a.runs, validate);
        eprintln!(
            "scale {scale}: {} triples written eight ways; accessing",
            triples.len()
        );
        let access = queries::run_all(a.workload, &written, a.runs);
        java.clone_from(&written.jelly.java);
        let mut entry = json!({
            "workload": a.workload.name(),
            "scale": scale,
            "triples": written.triples,
            "gar": written.gar_summary,
            "size_bytes": written.sizes,
            "write_seconds": written.write_seconds,
            "validate_share": written.validate_share,
            "load_seconds": access.load_seconds,
            "access_seconds": access.seconds,
            "access_rows": access.rows,
            "access_remote": access.remote,
        });
        if let Some(n) = generated {
            // lubm-uba: the triples UBA wrote, before the entailments were materialised.
            entry["triples_generated"] = json!(n);
        }
        workloads.push(entry);
    }
    let validate_scales = a
        .validate_scales
        .clone()
        .unwrap_or_else(|| a.scales.clone());
    let mut generated_by = "cargo run --release (in formats/)".to_owned();
    for (flag, value) in std::env::args()
        .skip(1)
        .collect::<Vec<_>>()
        .chunks(2)
        .map(|c| (c[0].clone(), c.get(1).cloned().unwrap_or_default()))
    {
        if flag != "--out" && flag != "--work" {
            generated_by.push_str(&format!(" {flag} {value}"));
        }
    }
    let results = json!({
        "suite": "formats",
        "generated_by": generated_by,
        "commit": command("git", &["rev-parse", "HEAD"]),
        "dirty": !command("git", &["status", "--porcelain", "--untracked-files=no"]).is_empty(),
        "date": command("date", &["-u", "+%Y-%m-%dT%H:%M:%SZ"]),
        "host": host(),
        "runs": a.runs,
        "gar_chunk_size": layouts::CHUNK_SIZE,
        "gar_validate_scales": validate_scales,
        "gar_validate_omitted": a.scales.iter().filter(|s| !validate_scales.contains(s)).map(|s| {
            format!("scale {s}: GAR is not written under Typing::Validate; formats/README.md says why")
        }).collect::<Vec<_>>(),
        "timing": "median of `runs` runs after one unmeasured run; local files",
        "versions": {
            "duckdb": queries::duckdb_version(),
            "hdt": "hdt 0.7 (Rust)",
            "graphar": graphar(),
            "parquet": "parquet 60 (Rust), zstd level 3 for GAR, SPO and VP",
            "datafusion": "datafusion 54 (Rust), the remote reader of GAR, SPO and VP",
            "jelly": jelly::versions(&java),
        },
        "workloads": workloads,
    });
    std::fs::write(
        &a.out,
        serde_json::to_string_pretty(&results).expect("JSON") + "\n",
    )
    .expect("the results file");
    eprintln!("wrote {}", a.out.display());
}
