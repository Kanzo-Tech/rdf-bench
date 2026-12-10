//! `fossil-bench <dir> <program.fossil> <out>`: one fossil program run the way a host runs it
//! since fossil-lang PR 71, which removed fossil's engine. fossil runs nothing: it compiles a
//! program to `fossil_sql::artefact()`, one `DuckDB` query per vertex type whose rows are its triples
//! `(s, type, p, o, datatype, lang)`, and the host runs those queries on its own engine.
//!
//! This is that host, natively, after fossil-lang's `crates/fossil-sql/tests/support`:
//!
//! 1. **compile** — the sources the program names are described on a native `DuckDB` (one
//!    `DESCRIBE` per source, as an editor describes them), every shape document it names is read
//!    from disk and registered, the program is checked, and `artefact()` lowers it to its queries;
//! 2. **run** — each query runs on one in-memory `DuckDB` and its rows are written, as they arrive,
//!    as N-Triples to `<out>/fossil.nt`.
//!
//! It prints one JSON line, `{"compile_ms", "run_ms", "triples", "bytes"}`, which `run.py` reads.
//! A program with an error, or that `artefact()` refuses, exits 1 with the reason.

use std::collections::HashSet;
use std::fs::File;
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use arrow_schema::Fields;
use fossil_base::test_support::NativeSystem;
use fossil_base::{FossilDb, SourceFile, System};
use fossil_hir::documents::register_missing_documents;
use fossil_profile::{Options, Rows, Source};

/// One profiler query's answer on `conn`: its fields, and every cell as text (the profiler's
/// queries cast what they select to `VARCHAR`).
fn answer(conn: &duckdb::Connection, sql: &str) -> duckdb::Result<(Fields, Rows)> {
    let mut stmt = conn.prepare(sql)?;
    let fields = stmt.query_arrow([])?.get_schema().fields().clone();
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let n = row.as_ref().column_count();
        out.push(
            (0..n)
                .map(|i| row.get::<_, Option<String>>(i))
                .collect::<duckdb::Result<_>>()?,
        );
    }
    Ok((fields, out))
}

/// The program at `path` compiled to its query: sources described, shape documents registered,
/// checked, lowered.
fn compile(path: &Path) -> Result<Vec<String>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let system: Arc<dyn System> = Arc::new(NativeSystem::with_providers(
        fossil_hir::providers::PROVIDERS,
    ));
    let mut db = FossilDb::new(system);
    let file = SourceFile::new(&db, text, path.to_string_lossy().into_owned());

    // Describe each source once per key, as the editor does before a check.
    let inputs = fossil_hir::lineage::inputs(&db, file);
    let mut seen = HashSet::new();
    let wanted: Vec<Source> = inputs
        .iter()
        .filter_map(|input| {
            let format = input.format.as_deref()?;
            fossil_profile::native_reader(format)?;
            let binding = input.binding.as_ref()?;
            if !Path::new(&input.location).is_file() || !seen.insert(input.key.as_str()) {
                return None;
            }
            Some(Source {
                binding: binding.as_str().into(),
                key: input.key.as_str().into(),
                location: input.location.clone(),
                format: format.to_string(),
                option: input.option.clone(),
                etag: String::new(),
            })
        })
        .collect();
    if !wanted.is_empty() {
        let conn = duckdb::Connection::open_in_memory().map_err(|e| e.to_string())?;
        let profile = fossil_profile::run(wanted, Options::TYPES, |sql| {
            answer(&conn, sql).map_err(|e| e.to_string())
        });
        for source in profile.sources {
            fossil_base::describe_columns(&mut db, source.descriptor);
        }
    }

    register_missing_documents(&mut db, file, &|db, location| {
        db.system()
            .read_file(Path::new(location))
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
    });

    let errors: Vec<String> = fossil_mir::program_diagnostics(&db, file)
        .into_iter()
        .filter(|d| d.severity == fossil_graph_schema::Severity::Error)
        .map(|d| format!("{}: {}", d.problem.code(), d.message()))
        .collect();
    if !errors.is_empty() {
        return Err(format!("compile: {}", errors.join("; ")));
    }
    fossil_sql::artefact(&db, file)
        .map(|a| a.types.into_iter().map(|t| t.sql).collect())
        .map_err(|e| format!("artefact: {e}"))
}

/// A literal's lexical form, escaped as N-Triples' `STRING_LITERAL_QUOTE` requires.
fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
}

/// A node: a blank node label as it is (`_:b…`, which fossil-lang writes for a `@subject` that
/// begins `_:`), an IRI between angle brackets.
fn node(term: &str, out: &mut String) {
    if term.starts_with("_:") {
        out.push_str(term);
    } else {
        out.push('<');
        out.push_str(term);
        out.push('>');
    }
}

/// Run `sql` and write its rows to `nt` as N-Triples: `o` is an IRI when the row has neither a
/// datatype nor a language tag (or a blank node, when it
/// begins `_:`), and a literal otherwise. Answers the number of triples.
fn run(queries: &[String], nt: &Path) -> Result<u64, String> {
    let conn = duckdb::Connection::open_in_memory().map_err(|e| e.to_string())?;
    let mut w = BufWriter::new(File::create(nt).map_err(|e| format!("{}: {e}", nt.display()))?);
    let mut line = String::new();
    let mut n = 0;
    // One query per vertex type (fossil-lang PR 82); the graph is the union of their rows.
    for sql in queries {
        let mut stmt = conn.prepare(sql).map_err(|e| format!("query: {e}"))?;
        let mut rows = stmt.query([]).map_err(|e| format!("query: {e}"))?;
        while let Some(r) = rows.next().map_err(|e| format!("query: {e}"))? {
            let get = |i| {
                r.get::<_, Option<String>>(i)
                    .map_err(|e| format!("row: {e}"))
            };
            let (s, p, o, datatype, lang) = (get(0)?, get(2)?, get(3)?, get(4)?, get(5)?);
            let (Some(s), Some(p), Some(o)) = (s, p, o) else {
                return Err("a row with a null subject, predicate or object".into());
            };
            line.clear();
            node(&s, &mut line);
            line.push_str(" <");
            line.push_str(&p);
            line.push_str("> ");
            match (lang, datatype) {
                (Some(lang), _) => {
                    line.push('"');
                    escape(&o, &mut line);
                    line.push_str("\"@");
                    line.push_str(&lang);
                }
                (None, Some(datatype)) => {
                    line.push('"');
                    escape(&o, &mut line);
                    line.push_str("\"^^<");
                    line.push_str(&datatype);
                    line.push('>');
                }
                (None, None) => node(&o, &mut line),
            }
            line.push_str(" .\n");
            w.write_all(line.as_bytes()).map_err(|e| e.to_string())?;
            n += 1;
        }
    }
    w.flush().map_err(|e| e.to_string())?;
    Ok(n)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dir, program, out] = args.as_slice() else {
        eprintln!("usage: fossil-bench <dir> <program.fossil> <out>");
        std::process::exit(2);
    };
    // Absolute, so every relative source and shape document resolves beside the program, as it
    // would for any reader of the file.
    let path: PathBuf = std::fs::canonicalize(Path::new(dir).join(program))
        .unwrap_or_else(|e| panic!("{dir}/{program}: {e}"));
    let out = Path::new(out);
    std::fs::create_dir_all(out).unwrap_or_else(|e| panic!("{}: {e}", out.display()));

    let started = Instant::now();
    let sql = compile(&path).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    });
    let compile_ms = started.elapsed().as_secs_f64() * 1e3;
    std::fs::write(out.join("fossil.sql"), sql.join(";\n\n") + ";\n")
        .expect("write the queries beside the output");

    let nt = out.join("fossil.nt");
    let started = Instant::now();
    let triples = run(&sql, &nt).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    });
    let run_ms = started.elapsed().as_secs_f64() * 1e3;
    let bytes = std::fs::metadata(&nt).map(|m| m.len()).unwrap_or(0);
    println!(
        "{{\"compile_ms\": {compile_ms:.3}, \"run_ms\": {run_ms:.3}, \"triples\": {triples}, \"bytes\": {bytes}}}"
    );
}
