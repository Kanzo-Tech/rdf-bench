//! The six accesses, on every layout that has an access path, and the time to load N-Triples:
//! timed on local files, and counted in requests and bytes over object storage ([`crate::remote`]).
//! Each workload states them in its own vocabulary ([`queries`]).

use std::fmt::Write as _;
use std::path::Path;

use duckdb::Connection;
use graphar_rdf::{Cardinality, Object, Schema, Storage};
use serde_json::{Map, Value, json};

use crate::layouts::{Vp, Written};
use crate::workload::Workload;
use crate::{median, remote, timed, timed_runs, zarr};

const UB: &str = "http://lubm.example.org/";
const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";

/// The times and the row counts of every access on every layout.
pub struct Access {
    pub load_seconds: Value,
    pub seconds: Value,
    /// Every run behind each median of `seconds`, in the order they ran.
    pub each: Value,
    pub rows: Value,
    pub remote: Value,
}

/// One access, as each layout asks it.
pub struct Query {
    name: String,
    /// On SPO's table `spo` and on GAR's view `rdf`, both `(subject, predicate, object)`.
    triples_sql: String,
    /// On GAR's own tables, where the access is better asked of them than of the view.
    gar_sql: Option<String>,
    /// As an HDT triple pattern, and the bounds of the objects' lexical form it returns.
    hdt: (Option<String>, Option<String>, Option<String>),
    object_range: Option<(String, String)>,
}

impl Query {
    /// The filter [`Query::object_range`] puts on an object as HDT and Zarr give it: the lexical
    /// form, between the quotes of a literal.
    fn in_range(&self, object: &str) -> bool {
        self.object_range.as_ref().is_none_or(|(low, high)| {
            let lexical = object
                .trim_start_matches('"')
                .split('"')
                .next()
                .unwrap_or("");
            low.as_str() <= lexical && lexical <= high.as_str()
        })
    }

    /// The access as the Jelly harness asks it.
    pub fn jelly(&self) -> crate::jelly::Access<'_> {
        crate::jelly::Access {
            name: &self.name,
            terms: [&self.hdt.0, &self.hdt.1, &self.hdt.2].map(|t| t.as_deref()),
            range: self
                .object_range
                .as_ref()
                .map(|(l, h)| (l.as_str(), h.as_str())),
        }
    }
}

/// The six accesses of `workload`.
pub fn queries(workload: Workload) -> Vec<Query> {
    match workload {
        Workload::Lubm => lubm(),
        Workload::LubmUba => lubm_uba(),
    }
}

/// `lubm-uba`'s accesses, as its `queries.json` states them: a triple pattern each, and a range on
/// the object's lexical form.
fn lubm_uba() -> Vec<Query> {
    use lubm_uba::Pattern;
    lubm_uba::queries()
        .into_iter()
        .filter(|q| q.kind == "access")
        .map(|q| {
            let [pattern] = &q.patterns[..] else {
                panic!("{}: an access is one triple pattern", q.name)
            };
            // Each bound term: its text in SPO's columns, and as an HDT pattern names it.
            let [s, p, o] = [0, 1, 2].map(|k| match &pattern[k] {
                Pattern::Var(_) => None,
                Pattern::Iri(i) => Some((i.clone(), i.clone())),
                Pattern::Literal(v, None) => Some((v.clone(), format!("\"{v}\""))),
                Pattern::Literal(..) => panic!("{}: lubm-uba's literals are simple", q.name),
            });
            let mut conditions = Vec::new();
            for (column, term) in [("subject", &s), ("predicate", &p), ("object", &o)] {
                if let Some((text, _)) = term {
                    conditions.push(format!("{column} = {}", lit(text)));
                }
            }
            let object_range = q.filters.first().map(|f| (f.low.clone(), f.high.clone()));
            if let Some((low, high)) = &object_range {
                conditions.push(format!("object BETWEEN {} AND {}", lit(low), lit(high)));
            }
            Query {
                name: q.name,
                triples_sql: format!(
                    "SELECT count(*) FROM rdf WHERE {}",
                    conditions.join(" AND ")
                ),
                gar_sql: None,
                hdt: (s.map(|t| t.1), p.map(|t| t.1), o.map(|t| t.1)),
                object_range,
            }
        })
        .collect()
}

fn lubm() -> Vec<Query> {
    let professor = format!("{UB}University0/Department0/Professor3");
    let student = format!("{UB}University0/Department0/Student7");
    let course = format!("{UB}University0/Department0/Course5");
    let takes = format!("{UB}takesCourse");
    let name = format!("{UB}name");
    let enrolled = format!("{UB}enrolled");
    vec![
        Query {
            name: "subject".to_owned(),
            triples_sql: format!("SELECT count(*) FROM rdf WHERE subject = '{professor}'"),
            gar_sql: None,
            hdt: (Some(professor.clone()), None, None),
            object_range: None,
        },
        Query {
            name: "predicate".to_owned(),
            triples_sql: format!("SELECT count(*) FROM rdf WHERE predicate = '{takes}'"),
            gar_sql: None,
            hdt: (None, Some(takes.clone()), None),
            object_range: None,
        },
        Query {
            name: "predicate_object".to_owned(),
            triples_sql: format!(
                "SELECT count(*) FROM rdf WHERE predicate = '{name}' AND object = 'Course 5'"
            ),
            gar_sql: None,
            hdt: (None, Some(name.clone()), Some("\"Course 5\"".to_owned())),
            object_range: None,
        },
        Query {
            name: "date_range".to_owned(),
            // SPO's dates are text, which for `YYYY-MM-DD` compares as the dates do.
            triples_sql: format!(
                "SELECT count(*) FROM rdf WHERE predicate = '{enrolled}' \
                 AND object BETWEEN '2015-01-01' AND '2015-12-31'"
            ),
            gar_sql: Some(
                "SELECT count(*) FROM \"Student\" \
                 WHERE \"enrolled\" BETWEEN DATE '2015-01-01' AND DATE '2015-12-31'"
                    .to_owned(),
            ),
            hdt: (None, Some(enrolled.clone()), None),
            object_range: Some(("2015-01-01".to_owned(), "2015-12-31".to_owned())),
        },
        Query {
            name: "out_neighbourhood".to_owned(),
            triples_sql: format!(
                "SELECT count(*) FROM rdf WHERE subject = '{student}' AND predicate = '{takes}'"
            ),
            gar_sql: None,
            hdt: (Some(student.clone()), Some(takes.clone()), None),
            object_range: None,
        },
        Query {
            name: "in_neighbourhood".to_owned(),
            triples_sql: format!(
                "SELECT count(*) FROM rdf WHERE predicate = '{takes}' AND object = '{course}'"
            ),
            gar_sql: None,
            hdt: (None, Some(takes), Some(course)),
            object_range: None,
        },
    ]
}

/// DuckDB's version, as the engine reports it.
pub fn duckdb_version() -> String {
    Connection::open_in_memory()
        .and_then(|c| c.query_row("SELECT version()", [], |r| r.get::<_, String>(0)))
        .unwrap_or_default()
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn lit(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// GAR's tables as DuckDB views over their chunks, and `rdf`, the RDF reading as one view: the
/// mapping's triples maps, each a branch of a `UNION ALL`, every object as text. With the SQL,
/// each branch and the predicate it reads.
fn gar_views(dir: &Path, schema: &Schema) -> (String, Vec<(String, String)>) {
    let mut sql = String::new();
    let glob = |p: String| lit(&dir.join(p).display().to_string());
    for label in schema.vertices.iter().map(|v| v.label.as_str()) {
        writeln!(
            sql,
            "CREATE VIEW {} AS SELECT * FROM read_parquet({});",
            quoted(label),
            glob(format!("vertex/{label}/properties/chunk*"))
        )
        .expect("a String");
    }
    for e in &schema.edges {
        writeln!(
            sql,
            "CREATE VIEW {} AS SELECT * FROM read_parquet({});",
            quoted(&e.triple()),
            glob(format!(
                "edge/{}/ordered_by_source/adj_list/part*/chunk*",
                e.triple()
            ))
        )
        .expect("a String");
    }
    let mut branches = Vec::new();
    for v in &schema.vertices {
        let t = quoted(&v.label);
        if let Some(class) = &v.class {
            branches.push((
                RDF_TYPE.to_owned(),
                format!(
                    "SELECT subject, {} AS predicate, {} AS object FROM {t}",
                    lit(RDF_TYPE),
                    lit(class)
                ),
            ));
        }
        for c in &v.columns {
            let col = quoted(&c.name);
            let tagged = c.storage() == Storage::LangString || c.object == Object::LangString;
            let value = if tagged {
                "v['value']"
            } else {
                "CAST(v AS VARCHAR)"
            };
            let rows = match c.cardinality {
                Cardinality::Set => format!("SELECT subject, unnest({col}) AS v FROM {t}"),
                Cardinality::Single => format!("SELECT subject, {col} AS v FROM {t}"),
            };
            branches.push((
                c.predicate.clone(),
                format!(
                    "SELECT subject, {} AS predicate, {value} AS object FROM ({rows}) WHERE v IS NOT NULL",
                    lit(&c.predicate)
                ),
            ));
        }
    }
    for e in &schema.edges {
        branches.push((
            e.predicate.clone(),
            format!(
                "SELECT s.subject, {} AS predicate, d.subject AS object FROM {} AS e \
                 JOIN {} AS s ON e.\"_graphArSrcIndex\" = s.\"_graphArVertexIndex\" \
                 JOIN {} AS d ON e.\"_graphArDstIndex\" = d.\"_graphArVertexIndex\"",
                lit(&e.predicate),
                quoted(&e.triple()),
                quoted(&e.source),
                quoted(&e.destination)
            ),
        ));
    }
    writeln!(sql, "CREATE VIEW rdf AS {};", union(&branches, None)).expect("a String");
    (sql, branches)
}

/// VP's tables as DuckDB views, each over its file, by its name.
fn vp_views(vp: &[Vp]) -> String {
    vp.iter()
        .map(|t| {
            format!(
                "CREATE VIEW {} AS SELECT * FROM read_parquet({});\n",
                quoted(&t.table),
                lit(&t.file.display().to_string())
            )
        })
        .collect()
}

/// The triples of VP's tables that can hold `predicate` (every table for none), as one
/// `UNION ALL` of `(subject, predicate, object)`: what a reader of the vertical partitioning
/// reads for a pattern, the one table of a bound predicate, or all of them.
fn vp_union(vp: &[Vp], predicate: Option<&str>) -> String {
    vp.iter()
        .filter(|t| predicate.is_none_or(|p| p == t.predicate))
        .map(|t| {
            format!(
                "SELECT subject, {} AS predicate, object FROM {}",
                lit(&t.predicate),
                quoted(&t.table)
            )
        })
        .collect::<Vec<_>>()
        .join("\nUNION ALL\n")
}

/// The branches that can hold `predicate` (all of them for none), as one `UNION ALL`: what a
/// reader that has the mapping reads for a pattern whose predicate is bound.
fn union(branches: &[(String, String)], predicate: Option<&str>) -> String {
    branches
        .iter()
        .filter(|(p, _)| predicate.is_none_or(|q| p == q))
        .map(|(_, sql)| sql.as_str())
        .collect::<Vec<_>>()
        .join("\nUNION ALL\n")
}

fn count(con: &Connection, sql: &str) -> u64 {
    con.query_row(sql, [], |r| r.get::<_, i64>(0))
        .unwrap_or_else(|e| panic!("{sql}: {e}")) as u64
}

/// A term of an HDT pattern as Zarr's dictionaries hold it.
fn zarr_term(t: &str) -> String {
    match t.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
        Some(simple) => simple.to_owned(),
        None => format!("<{t}>"),
    }
}

/// Every access on SPO, VP, GAR, HDT and Zarr, and N-Triples' and HDT's load times.
pub fn run_all(workload: Workload, w: &Written, runs: usize) -> Access {
    let spo = Connection::open_in_memory().expect("DuckDB");
    spo.execute_batch(&format!(
        "CREATE VIEW rdf AS SELECT * FROM read_parquet({});",
        lit(&w.spo.display().to_string())
    ))
    .expect("the SPO view");
    let vp = Connection::open_in_memory().expect("DuckDB");
    vp.execute_batch(&vp_views(&w.vp)).expect("the VP views");
    let gar = Connection::open_in_memory().expect("DuckDB");
    let (setup, branches) = gar_views(&w.gar, &w.schema);
    gar.execute_batch(&setup).expect("the GAR views");

    let (nt_seconds, nt_count) = timed(runs, || {
        let bytes = std::fs::read(&w.nt).expect("NT");
        oxttl::NTriplesParser::new().for_slice(&bytes).count()
    });
    assert_eq!(nt_count, w.triples, "N-Triples parses to every triple");
    let (hdt_load, h) = timed(runs, || {
        let file = std::fs::File::open(&w.hdt).expect("HDT");
        hdt::Hdt::read(std::io::BufReader::new(file)).expect("HDT read")
    });
    // The whole graph, every layout: the counts must be the triples.
    assert_eq!(
        count(&spo, "SELECT count(*) FROM rdf") as usize,
        w.triples,
        "SPO"
    );
    assert_eq!(
        count(&gar, "SELECT count(*) FROM rdf") as usize,
        w.triples,
        "GAR"
    );
    // And GAR's triples, read through the mapping's triples maps, are SPO's, as a set of
    // (subject, predicate, object) texts: the round trip, every literal in its canonical form.
    let spo_file = lit(&w.spo.display().to_string());
    let differ = count(
        &gar,
        &format!(
            "SELECT count(*) FROM (\
             (SELECT subject, predicate, object FROM rdf \
              EXCEPT SELECT subject, predicate, object FROM read_parquet({spo_file})) \
             UNION ALL \
             (SELECT subject, predicate, object FROM read_parquet({spo_file}) \
              EXCEPT SELECT subject, predicate, object FROM rdf))"
        ),
    );
    assert_eq!(differ, 0, "GAR does not read back as the triples written");
    assert_eq!(
        count(
            &vp,
            &format!("SELECT count(*) FROM ({}) AS rdf", vp_union(&w.vp, None))
        ) as usize,
        w.triples,
        "VP"
    );

    let local_zarr = zarr::Zarr::open_local(&w.zarr);
    let rt = tokio::runtime::Runtime::new().expect("a runtime");
    let mut seconds = Map::new();
    let mut rows = Map::new();
    let mut each = Map::new();
    let mut remote_costs = Map::new();
    for q in queries(workload) {
        let (spo_t, spo_n) = timed_runs(runs, || count(&spo, &q.triples_sql));
        // VP: the table of the bound predicate, or every table.
        let vp_sql = q.triples_sql.replace(
            "FROM rdf",
            &format!("FROM ({}) AS rdf", vp_union(&w.vp, q.hdt.1.as_deref())),
        );
        let (vp_t, vp_n) = timed_runs(runs, || count(&vp, &vp_sql));
        // GAR twice: through the view of every triples map, and through the ones that can hold
        // the bound predicate (or the typed table, for the date range).
        let (view_t, view_n) = timed_runs(runs, || count(&gar, &q.triples_sql));
        let routed = q.gar_sql.clone().unwrap_or_else(|| {
            q.triples_sql.replace(
                "FROM rdf",
                &format!("FROM ({}) AS rdf", union(&branches, q.hdt.1.as_deref())),
            )
        });
        let (gar_t, gar_n) = timed_runs(runs, || count(&gar, &routed));
        let (hdt_t, hdt_n) = timed_runs(runs, || {
            let (s, p, o) = &q.hdt;
            h.triples_with_pattern(s.as_deref(), p.as_deref(), o.as_deref())
                .filter(|t| q.in_range(t[2].as_ref()))
                .count() as u64
        });
        let in_range = |o: &str| q.in_range(o);
        let pattern = zarr::Pattern {
            terms: [&q.hdt.0, &q.hdt.1, &q.hdt.2].map(|t| t.as_deref().map(zarr_term)),
            object_filter: q
                .object_range
                .is_some()
                .then_some(&in_range as &dyn Fn(&str) -> bool),
        };
        let (zarr_t, zarr_n) = timed_runs(runs, || local_zarr.count(&pattern));
        let [spo_s, vp_s, view_s, gar_s, hdt_s, zarr_s] =
            [&spo_t, &vp_t, &view_t, &gar_t, &hdt_t, &zarr_t].map(|t| median(t));
        let jelly = &w.jelly.access[q.name.as_str()];
        let (jelly_s, jelly_n) = (
            jelly["seconds"].as_f64().expect("seconds"),
            jelly["rows"].as_u64().expect("rows"),
        );
        assert!(
            spo_n == gar_n
                && vp_n == gar_n
                && gar_n == hdt_n
                && view_n == gar_n
                && zarr_n == gar_n
                && jelly_n == gar_n,
            "{}: SPO {spo_n}, VP {vp_n}, GAR {gar_n} (view {view_n}), HDT {hdt_n}, Zarr {zarr_n}, Jelly {jelly_n}",
            q.name
        );
        seconds.insert(
            q.name.clone(),
            json!({"spo": spo_s, "vp": vp_s, "gar": gar_s, "gar_view": view_s, "hdt": hdt_s, "zarr": zarr_s, "jelly": jelly_s}),
        );
        each.insert(
            q.name.clone(),
            json!({"spo": spo_t, "vp": vp_t, "gar": gar_t, "gar_view": view_t, "hdt": hdt_t, "zarr": zarr_t}),
        );
        rows.insert(q.name.clone(), json!(gar_n));

        // Over object storage, cold: requests and bytes, and the same answer.
        let spo_dir = w.spo.parent().expect("a directory");
        let spo_file = w.spo.file_name().expect("a file").to_string_lossy();
        let spo_layout = remote::Layout::Files(vec![("rdf".to_owned(), spo_file.into_owned())]);
        let (spo_r, spo_cost) =
            rt.block_on(remote::count_sql(spo_dir, &spo_layout, &q.triples_sql));
        let vp_dir = w.vp[0].file.parent().expect("VP's directory");
        let vp_layout = remote::Layout::Files(
            w.vp.iter()
                .map(|t| {
                    let file = t.file.file_name().expect("a file").to_string_lossy();
                    (t.table.clone(), file.into_owned())
                })
                .collect(),
        );
        let (vp_r, vp_cost) = rt.block_on(remote::count_sql(vp_dir, &vp_layout, &vp_sql));
        let gar_layout = remote::Layout::Gar(&w.gar_info);
        let (gar_r, gar_cost) = rt.block_on(remote::count_sql(&w.gar, &gar_layout, &routed));
        let (zarr_r, zarr_cost) = remote::count_zarr(&w.zarr, &pattern);
        assert!(
            spo_r == gar_n && vp_r == gar_n && gar_r == gar_n && zarr_r == gar_n,
            "{} remote: SPO {spo_r}, VP {vp_r}, GAR {gar_r}, Zarr {zarr_r}, local {gar_n}",
            q.name
        );
        remote_costs.insert(
            q.name.clone(),
            json!({
                "spo": spo_cost,
                "vp": vp_cost,
                "gar": gar_cost,
                "zarr": zarr_cost,
                "hdt": remote::whole(&w.hdt),
                "nt_gz": remote::whole(&w.nt.with_extension("nt.gz")),
                "jelly": remote::whole(&w.jelly_file),
            }),
        );
    }
    Access {
        load_seconds: json!({
            "nt_parse": nt_seconds,
            "hdt_open": hdt_load,
            "jelly_decode": w.jelly.decode_seconds,
        }),
        seconds: Value::Object(seconds),
        each: Value::Object(each),
        rows: Value::Object(rows),
        remote: Value::Object(remote_costs),
    }
}
