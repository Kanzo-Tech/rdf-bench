//! Jelly, the binary RDF stream format over Protocol Buffers (<https://w3id.org/jelly>), written
//! and read by its reference implementation, Jelly-JVM through Apache Jena, in the harness under
//! `jelly/`: there is no Rust implementation to read it with in this process. The harness writes
//! the N-Triples as one flat stream of triples, decodes it whole, and answers each access by a
//! full decode, Jelly having no access path; it times each as [`crate::timed`] does, and its
//! counts are held to every other layout's.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::Value;

/// The harness, as `mvn -B -f jelly/pom.xml package` builds it.
const JAR: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/jelly/target/formats-jelly.jar"
);

/// The JVM's heap: enough to hold scale 60's triples as Jena nodes, and stated, so the run does
/// not depend on the host's default.
pub const HEAP: &str = "-Xmx4g";

/// One access as the harness asks it: an unbound term is `None`, a bound object is an IRI or a
/// simple literal in quotes, and `range` bounds the object's lexical form.
pub struct Access<'a> {
    pub name: &'a str,
    pub terms: [Option<&'a str>; 3],
    pub range: Option<(&'a str, &'a str)>,
}

/// What the harness measured: its answer as it printed it.
pub struct Jelly {
    pub write_seconds: f64,
    pub decode_seconds: f64,
    pub bytes: u64,
    pub triples: usize,
    /// Each access's `seconds` and `rows`, by name.
    pub access: Value,
    pub java: String,
}

/// Writes `nt` as Jelly at `out` and runs `accesses` on it, `runs` times each after one
/// unmeasured run.
pub fn run(nt: &Path, out: &Path, runs: usize, accesses: &[Access<'_>]) -> Jelly {
    assert!(
        Path::new(JAR).exists(),
        "{JAR} is missing: build it with `mvn -B -f jelly/pom.xml package`"
    );
    let mut child = Command::new("java")
        .args([HEAP, "-jar", JAR])
        .arg(nt)
        .arg(out)
        .arg(runs.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("java");
    let mut lines = String::new();
    for a in accesses {
        let [s, p, o] = a.terms.map(Option::unwrap_or_default);
        let (low, high) = a.range.unwrap_or_default();
        lines.push_str(&format!("{}\t{s}\t{p}\t{o}\t{low}\t{high}\n", a.name));
    }
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(lines.as_bytes())
        .expect("the accesses");
    let output = child.wait_with_output().expect("the harness");
    assert!(output.status.success(), "the Jelly harness failed");
    let v: Value = serde_json::from_slice(&output.stdout).expect("the harness's JSON");
    Jelly {
        write_seconds: v["write_seconds"].as_f64().expect("write_seconds"),
        decode_seconds: v["decode_seconds"].as_f64().expect("decode_seconds"),
        bytes: v["bytes"].as_u64().expect("bytes"),
        triples: v["triples"].as_u64().expect("triples") as usize,
        access: v["access"].clone(),
        java: v["java"].as_str().unwrap_or_default().to_owned(),
    }
}

/// The harness's Jelly-JVM and Jena, as `jelly/pom.xml` pins them, and the JVM that ran it.
pub fn versions(java: &str) -> String {
    let pom = include_str!("../jelly/pom.xml");
    let version = |artifact: &str| {
        pom.split(&format!("<artifactId>{artifact}</artifactId>"))
            .nth(1)
            .and_then(|rest| rest.split("<version>").nth(1))
            .and_then(|rest| rest.split('<').next())
            .unwrap_or_default()
            .to_owned()
    };
    format!(
        "jelly-jena {} on Jena {} (Java {java}, {HEAP}), preset BIG_STRICT, a flat stream of triples",
        version("jelly-jena"),
        version("jena-arq"),
    )
}
