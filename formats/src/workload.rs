//! The workloads the suite runs (`--workload`): its triples at a scale, its shapes and how each
//! subject is typed by them, and the six accesses in its vocabulary.

use std::collections::{BTreeMap, HashMap};

use graphar_rdf::Subject;
use oxrdf::{NamedOrBlankNode, Triple};

/// A workload of `../workloads`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Workload {
    /// `workloads/lubm`: universities in the shape of LUBM's, with typed literals, each subject
    /// typed by the one class its shape fixes.
    Lubm,
    /// `workloads/lubm-uba`: LUBM as UBA 1.7 generates it, with the entailments of its 14 queries
    /// materialised; `rdf:type` is a set, and each subject is typed by the shape map the
    /// generator states.
    LubmUba,
}

impl Workload {
    /// By its name on the command line and in the results file.
    pub fn parse(name: &str) -> Self {
        match name {
            "lubm" => Self::Lubm,
            "lubm-uba" => Self::LubmUba,
            other => panic!("no workload {other}: lubm or lubm-uba"),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Lubm => "lubm",
            Self::LubmUba => "lubm-uba",
        }
    }

    /// The triples of `scale`, and, where the workload materialises entailments, how many of them
    /// the generator wrote.
    pub fn triples(self, scale: u32) -> (Vec<Triple>, Option<usize>) {
        match self {
            Self::Lubm => (lubm::generate(scale), None),
            Self::LubmUba => {
                let (triples, raw) = lubm_uba::data(scale);
                (triples, Some(raw))
            }
        }
    }

    /// The SHACL shapes, Turtle.
    pub fn shapes(self) -> &'static str {
        match self {
            Self::Lubm => lubm::SHAPES,
            Self::LubmUba => lubm_uba::SHAPES,
        }
    }

    /// The triples as graphar-rdf's writer takes them: each subject's triples together, distinct,
    /// the subjects in IRI order, each with the vertex type its producer made it for, which the
    /// writer assumes. `lubm`'s generator makes each subject for the one shape that fixes its class
    /// (`lubm::label`); `lubm-uba`'s shapes fix none, and its generator states each node's shape
    /// in its shape map.
    pub fn subjects(self, triples: &[Triple], schema: &graphar_rdf::Schema) -> Vec<Subject> {
        let mut by_subject: BTreeMap<&str, Vec<Triple>> = BTreeMap::new();
        for t in triples {
            let NamedOrBlankNode::NamedNode(s) = &t.subject else {
                panic!("{t}: the workloads have no blank-node subject")
            };
            by_subject.entry(s.as_str()).or_default().push(t.clone());
        }
        let nodes: HashMap<String, String> = match self {
            Self::Lubm => HashMap::new(),
            Self::LubmUba => {
                let label: HashMap<&str, &str> = schema
                    .vertices
                    .iter()
                    .map(|v| (v.shape.as_deref().expect("a shape"), v.label.as_str()))
                    .collect();
                lubm_uba::shape_map(triples)
                    .into_iter()
                    .map(|(node, shape)| (node, label[shape.as_str()].to_owned()))
                    .collect()
            }
        };
        by_subject
            .into_iter()
            .map(|(s, mut triples)| {
                triples.sort_by_key(ToString::to_string);
                triples.dedup();
                let label = match self {
                    Self::Lubm => lubm::label(schema, &triples).to_owned(),
                    Self::LubmUba => nodes
                        .get(s)
                        .unwrap_or_else(|| panic!("<{s}> is in no shape map"))
                        .clone(),
                };
                Subject { label, triples }
            })
            .collect()
    }
}
