//! **LUBM as its own generator makes it**, for the suites that run the benchmark as the reference
//! systems do (RDF-3X, HDT, TPF/Comunica, S2RDF): no reasoner at query time, the entailments the
//! queries need materialised into the data.
//!
//! - [`uba`]: the data of UBA 1.7, LUBM's generator (Guo, Pan and Heflin, 2005), ported.
//! - [`materialise`]: the entailments of `univ-bench.owl` LUBM's 14 queries ask for, as explicit
//!   rules, axiom by axiom.
//! - [`SHAPES`] and [`shape_map`]: the closed SHACL shapes the materialised graph conforms to,
//!   one per class UBA generates a node as, and which shape each subject is.
//! - [`QUERIES`] and [`answer`]: the six accesses of `formats/` and LUBM's 14 queries as basic
//!   graph patterns, with LUBM's published answers for one university; a small evaluator to
//!   check them.

pub mod materialise;
pub mod uba;

use std::collections::{BTreeMap, HashMap};

use oxrdf::{NamedOrBlankNode, Term, Triple};
use serde_json::Value;

pub use materialise::materialise;
pub use uba::generate;

/// The SHACL shapes, Turtle (`shapes.ttl`).
pub const SHAPES: &str = include_str!("../shapes.ttl");

/// The workload, JSON (`queries.json`): every suite reads it.
pub const QUERIES: &str = include_str!("../queries.json");

/// The namespace of the shapes.
pub const SHAPE: &str = "http://lubm-uba.example.org/shape/";

/// The classes UBA states besides the one it generates a node as: the roles it gives a graduate
/// student (`_generateRaTa`, which writes them about an existing student).
const ROLES: [&str; 2] = ["TeachingAssistant", "ResearchAssistant"];

/// The materialised graph of `universities` universities, and how many triples UBA wrote.
#[must_use]
pub fn data(universities: u32) -> (Vec<Triple>, usize) {
    let raw = generate(universities);
    let n = raw.len();
    (materialise(&raw), n)
}

/// University `index`'s materialised triples alone. The rules derive nothing across universities,
/// so the union over `0..n` is [`data`]`(n)`'s graph (a university named by several is typed in each).
#[must_use]
pub fn university(index: u32) -> Vec<Triple> {
    materialise(&uba::generate_university(index))
}

/// Each subject's shape, by its IRI and the shape's IRI: the class UBA generated it as, which is
/// its one `rdf:type` in `ub:` but for a teaching or research assistant's role. A function of the
/// raw or the materialised triples alike, since the rules only add classes above the generated
/// one, and roles.
///
/// # Panics
/// When a subject has no generated class, or two: UBA writes none such.
#[must_use]
pub fn shape_map(triples: &[Triple]) -> BTreeMap<String, String> {
    let generated: HashMap<&str, ()> = [
        "University",
        "Department",
        "ResearchGroup",
        "FullProfessor",
        "AssociateProfessor",
        "AssistantProfessor",
        "Lecturer",
        "UndergraduateStudent",
        "GraduateStudent",
        "Course",
        "GraduateCourse",
        "Publication",
    ]
    .into_iter()
    .map(|c| (c, ()))
    .collect();
    let mut classes: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for t in triples {
        let NamedOrBlankNode::NamedNode(s) = &t.subject else {
            continue;
        };
        let entry = classes.entry(s.as_str().to_owned()).or_default();
        if t.predicate.as_str() != uba::RDF_TYPE {
            continue;
        }
        if let Term::NamedNode(c) = &t.object
            && let Some(local) = c.as_str().strip_prefix(uba::UB)
            && generated.contains_key(local)
            && !ROLES.contains(&local)
        {
            entry.push(local);
        }
    }
    classes
        .into_iter()
        .map(|(subject, cs)| {
            // The most specific: a generated class none of the others is below.
            let below = |a: &str, b: &str| {
                materialise::SUBCLASS
                    .iter()
                    .any(|(sub, sup)| *sub == a && *sup == b)
            };
            let specific: Vec<&str> = cs
                .iter()
                .copied()
                .filter(|a| !cs.iter().any(|b| b != a && below(b, a)))
                .collect();
            let [class] = specific[..] else {
                panic!("<{subject}> is generated as {specific:?}");
            };
            (subject, format!("{SHAPE}{class}"))
        })
        .collect()
}

/// The shape map as ShapeMap text (`<node>@<shape>`, one association per line), as
/// `shape-map.txt` holds it.
#[must_use]
pub fn shape_map_text(map: &BTreeMap<String, String>) -> String {
    map.iter().map(|(n, s)| format!("<{n}>@<{s}>\n")).collect()
}

/// A term of a query: a variable, an IRI, or a literal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pattern {
    /// `?name`.
    Var(String),
    /// An IRI, prefixes expanded.
    Iri(String),
    /// A literal: its lexical form and datatype (`None`: a simple literal).
    Literal(String, Option<String>),
}

/// A filter on a variable's lexical form, inclusive.
#[derive(Clone, Debug)]
pub struct Filter {
    pub variable: String,
    pub low: String,
    pub high: String,
}

/// One query of the workload.
#[derive(Clone, Debug)]
pub struct Query {
    pub name: String,
    /// `access` (one triple pattern) or `bgp`.
    pub kind: String,
    pub patterns: Vec<[Pattern; 3]>,
    pub filters: Vec<Filter>,
    /// LUBM's published answer for one university, for the 14 queries.
    pub lubm_answer_1: Option<u64>,
}

/// The queries of [`QUERIES`].
///
/// # Panics
/// Never: the file is this crate's.
#[must_use]
pub fn queries() -> Vec<Query> {
    let doc: Value = serde_json::from_str(QUERIES).expect("queries.json");
    let prefixes = doc["prefixes"].as_object().expect("prefixes");
    let term = |v: &Value| -> Pattern {
        if let Some(text) = v.as_str() {
            if let Some(var) = text.strip_prefix('?') {
                return Pattern::Var(var.to_owned());
            }
            if let Some((prefix, local)) = text.split_once(':')
                && let Some(ns) = prefixes.get(prefix).and_then(Value::as_str)
            {
                return Pattern::Iri(format!("{ns}{local}"));
            }
            return Pattern::Iri(text.to_owned());
        }
        Pattern::Literal(
            v["value"].as_str().expect("a literal's value").to_owned(),
            v["datatype"].as_str().map(str::to_owned),
        )
    };
    doc["queries"]
        .as_array()
        .expect("queries")
        .iter()
        .map(|q| Query {
            name: q["name"].as_str().expect("a name").to_owned(),
            kind: q["kind"].as_str().expect("a kind").to_owned(),
            patterns: q["patterns"]
                .as_array()
                .expect("patterns")
                .iter()
                .map(|p| {
                    let p = p.as_array().expect("a pattern");
                    [term(&p[0]), term(&p[1]), term(&p[2])]
                })
                .collect(),
            filters: q["filters"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|f| Filter {
                    variable: f["variable"]
                        .as_str()
                        .expect("a variable")
                        .trim_start_matches('?')
                        .to_owned(),
                    low: f["low"].as_str().expect("low").to_owned(),
                    high: f["high"].as_str().expect("high").to_owned(),
                })
                .collect(),
            lubm_answer_1: q["lubm_answer_1"].as_u64(),
        })
        .collect()
}

/// Triples indexed for [`answer`].
pub struct Index {
    terms: HashMap<Term, u32>,
    lexical: Vec<String>,
    triples: Vec<[u32; 3]>,
    by_s: HashMap<u32, Vec<usize>>,
    by_p: HashMap<u32, Vec<usize>>,
    by_o: HashMap<u32, Vec<usize>>,
}

impl Index {
    /// Indexes `triples`.
    #[must_use]
    pub fn new(triples: &[Triple]) -> Self {
        let mut ix = Self {
            terms: HashMap::new(),
            lexical: Vec::new(),
            triples: Vec::with_capacity(triples.len()),
            by_s: HashMap::new(),
            by_p: HashMap::new(),
            by_o: HashMap::new(),
        };
        for t in triples {
            let ids = [
                ix.id(Term::from(t.subject.clone())),
                ix.id(t.predicate.clone().into()),
                ix.id(t.object.clone()),
            ];
            let at = ix.triples.len();
            ix.triples.push(ids);
            ix.by_s.entry(ids[0]).or_default().push(at);
            ix.by_p.entry(ids[1]).or_default().push(at);
            ix.by_o.entry(ids[2]).or_default().push(at);
        }
        ix
    }

    fn id(&mut self, t: Term) -> u32 {
        if let Some(&i) = self.terms.get(&t) {
            return i;
        }
        let i = self.lexical.len() as u32;
        self.lexical.push(match &t {
            Term::NamedNode(n) => n.as_str().to_owned(),
            Term::Literal(l) => l.value().to_owned(),
            other => other.to_string(),
        });
        self.terms.insert(t, i);
        i
    }

    fn constant(&self, p: &Pattern) -> Option<Option<u32>> {
        let term: Term = match p {
            Pattern::Var(_) => return None,
            Pattern::Iri(i) => oxrdf::NamedNode::new_unchecked(i.as_str()).into(),
            Pattern::Literal(v, None) => oxrdf::Literal::new_simple_literal(v.as_str()).into(),
            Pattern::Literal(v, Some(dt)) => oxrdf::Literal::new_typed_literal(
                v.as_str(),
                oxrdf::NamedNode::new_unchecked(dt.as_str()),
            )
            .into(),
        };
        Some(self.terms.get(&term).copied())
    }
}

/// The number of solutions of `query` over `ix`: one per solution, as SPARQL's `SELECT *`
/// without `DISTINCT` counts them.
#[must_use]
pub fn answer(ix: &Index, query: &Query) -> u64 {
    let mut bound: HashMap<String, u32> = HashMap::new();
    let mut done = vec![false; query.patterns.len()];
    solve(ix, query, &mut bound, &mut done)
}

fn solve(ix: &Index, q: &Query, bound: &mut HashMap<String, u32>, done: &mut [bool]) -> u64 {
    // The next pattern: the one with the fewest candidates.
    let resolve = |p: &Pattern, bound: &HashMap<String, u32>| -> Option<Option<u32>> {
        match p {
            Pattern::Var(v) => bound.get(v).map(|&i| Some(i)),
            other => ix.constant(other),
        }
    };
    let mut best: Option<(usize, Vec<usize>)> = None;
    for (i, p) in q.patterns.iter().enumerate() {
        if done[i] {
            continue;
        }
        let ids: Vec<Option<Option<u32>>> = p.iter().map(|t| resolve(t, bound)).collect();
        if ids.iter().any(|t| matches!(t, Some(None))) {
            return 0; // a constant not in the graph
        }
        let lists = [&ix.by_s, &ix.by_p, &ix.by_o];
        let candidates: Vec<usize> = (0..3)
            .filter_map(|k| ids[k].flatten().map(|id| lists[k].get(&id)))
            .map(|l| l.cloned().unwrap_or_default())
            .min_by_key(Vec::len)
            .unwrap_or_else(|| (0..ix.triples.len()).collect());
        if best
            .as_ref()
            .is_none_or(|(_, c)| candidates.len() < c.len())
        {
            best = Some((i, candidates));
        }
    }
    let Some((i, candidates)) = best else {
        let pass = q.filters.iter().all(|f| {
            let v = &ix.lexical[bound[&f.variable] as usize];
            f.low.as_str() <= v.as_str() && v.as_str() <= f.high.as_str()
        });
        return u64::from(pass);
    };
    done[i] = true;
    let mut n = 0;
    'triples: for at in candidates {
        let t = ix.triples[at];
        let mut added = Vec::new();
        for (k, p) in q.patterns[i].iter().enumerate() {
            let ok = match p {
                Pattern::Var(v) => match bound.get(v) {
                    Some(&b) => b == t[k],
                    None => {
                        bound.insert(v.clone(), t[k]);
                        added.push(v.clone());
                        true
                    }
                },
                other => ix.constant(other) == Some(Some(t[k])),
            };
            if !ok {
                for v in added {
                    bound.remove(&v);
                }
                continue 'triples;
            }
        }
        n += solve(ix, q, bound, done);
        for v in added {
            bound.remove(&v);
        }
    }
    done[i] = false;
    n
}

#[cfg(test)]
mod by_university {
    use std::collections::HashSet;

    #[test]
    fn the_universities_one_by_one_are_the_graph() {
        let whole: HashSet<_> = super::data(3).0.into_iter().collect();
        let parts: HashSet<_> = (0..3).flat_map(super::university).collect();
        assert_eq!(parts, whole);
    }
}
