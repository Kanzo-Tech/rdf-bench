//! The workloads the suite runs (`--workload`): its triples at a scale, its shapes and how each
//! subject is typed by them, and the six accesses in its vocabulary.

use std::collections::HashMap;

use graphar_rdf::ShapeMap;
use oxrdf::Triple;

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

    /// The shape map GAR is written under `Typing::Assume` with: by class for `lubm`, whose
    /// shapes each fix one; the generator's, by node, for `lubm-uba`, whose shapes fix none.
    pub fn shape_map(self, triples: &[Triple], schema: &graphar_rdf::Schema) -> ShapeMap {
        match self {
            Self::Lubm => ShapeMap::ByClass,
            Self::LubmUba => {
                let label: HashMap<&str, &str> = schema
                    .vertices
                    .iter()
                    .map(|v| (v.shape.as_deref().expect("a shape"), v.label.as_str()))
                    .collect();
                ShapeMap::Nodes(
                    lubm_uba::shape_map(triples)
                        .into_iter()
                        .map(|(node, shape)| (node, label[shape.as_str()].to_owned()))
                        .collect(),
                )
            }
        }
    }
}
