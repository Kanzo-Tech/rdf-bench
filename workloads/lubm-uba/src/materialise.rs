//! The entailments of the LUBM ontology (`univ-bench.owl`) that LUBM's 14 queries ask for,
//! materialised into the data, as the systems that run LUBM without a reasoner at query time do
//! (RDF-3X, HDT, S2RDF, TPF): a fixpoint of the explicit rules below, each one an axiom of the
//! ontology, over the triples UBA wrote. Nothing else is derived: in particular, no class
//! membership that only an existential with no named witness entails, and no `owl:sameAs`.
//!
//! The axioms, as `univ-bench.owl` states them (`ub:` is its namespace):
//!
//! - **Class hierarchy** ([`SUBCLASS`], `rdfs:subClassOf`, and the `owl:intersectionOf` of each
//!   defined class read as a subclass of its named conjunct): a member of a class is a member of
//!   every class above it.
//! - **Defined classes** ([`DEFINED`], the `owl:equivalentClass`/`owl:intersectionOf` of
//!   `Person` (or nothing, for `Dean`) and an `owl:someValuesFrom` restriction): a node that has
//!   the named conjunct and an edge of the property to a member of the filler is a member.
//! - **Property hierarchy** ([`SUBPROPERTY`], `rdfs:subPropertyOf`).
//! - **Inverses** ([`INVERSE`], `owl:inverseOf`), both ways.
//! - **Transitivity** of `ub:subOrganizationOf` (`owl:TransitiveProperty`).
//! - **Domains and ranges** ([`DOMAIN`], [`RANGE`], `rdfs:domain` and `rdfs:range` of the object
//!   properties UBA writes): on this data they type nothing the class hierarchy does not, and are
//!   applied for completeness.

use std::collections::{HashMap, HashSet};

use oxrdf::{NamedNode, Term, Triple};

use crate::uba::{RDF_TYPE, UB};

/// `rdfs:subClassOf` between named classes, as stated in `univ-bench.owl`, with the named
/// conjunct of each defined class (`Chair ≡ Person ⊓ ∃headOf.Department` gives `Chair ⊑ Person`).
pub const SUBCLASS: &[(&str, &str)] = &[
    ("AdministrativeStaff", "Employee"),
    ("Article", "Publication"),
    ("AssistantProfessor", "Professor"),
    ("AssociateProfessor", "Professor"),
    ("Book", "Publication"),
    ("Chair", "Professor"),
    ("Chair", "Person"),
    ("ClericalStaff", "AdministrativeStaff"),
    ("College", "Organization"),
    ("ConferencePaper", "Article"),
    ("Course", "Work"),
    ("Dean", "Professor"),
    ("Department", "Organization"),
    ("Director", "Person"),
    ("Employee", "Person"),
    ("Faculty", "Employee"),
    ("FullProfessor", "Professor"),
    ("GraduateCourse", "Course"),
    ("GraduateStudent", "Person"),
    ("Institute", "Organization"),
    ("JournalArticle", "Article"),
    ("Lecturer", "Faculty"),
    ("Manual", "Publication"),
    ("PostDoc", "Faculty"),
    ("Professor", "Faculty"),
    ("Program", "Organization"),
    ("Research", "Work"),
    ("ResearchAssistant", "Person"),
    ("ResearchGroup", "Organization"),
    ("Software", "Publication"),
    ("Specification", "Publication"),
    ("Student", "Person"),
    ("SystemsStaff", "AdministrativeStaff"),
    ("TeachingAssistant", "Person"),
    ("TechnicalReport", "Article"),
    ("UndergraduateStudent", "Student"),
    ("University", "Organization"),
    ("UnofficialPublication", "Publication"),
    ("VisitingProfessor", "Professor"),
];

/// The defined classes: `(class, conjunct, property, filler)` for `class ≡ conjunct ⊓
/// ∃property.filler`, read in the direction that types a node (`conjunct` empty: no conjunct).
pub const DEFINED: &[(&str, &str, &str, &str)] = &[
    ("Chair", "Person", "headOf", "Department"),
    ("Dean", "", "headOf", "College"),
    ("Director", "Person", "headOf", "Program"),
    ("Employee", "Person", "worksFor", "Organization"),
    ("Student", "Person", "takesCourse", "Course"),
    (
        "TeachingAssistant",
        "Person",
        "teachingAssistantOf",
        "Course",
    ),
];

/// `rdfs:subPropertyOf`.
pub const SUBPROPERTY: &[(&str, &str)] = &[
    ("doctoralDegreeFrom", "degreeFrom"),
    ("headOf", "worksFor"),
    ("mastersDegreeFrom", "degreeFrom"),
    ("undergraduateDegreeFrom", "degreeFrom"),
    ("worksFor", "memberOf"),
];

/// `owl:inverseOf`.
pub const INVERSE: &[(&str, &str)] = &[("memberOf", "member"), ("degreeFrom", "hasAlumnus")];

/// `owl:TransitiveProperty`.
pub const TRANSITIVE: &[&str] = &["subOrganizationOf"];

/// `rdfs:domain` of the object properties UBA writes, and of those the rules derive.
pub const DOMAIN: &[(&str, &str)] = &[
    ("advisor", "Person"),
    ("degreeFrom", "Person"),
    ("doctoralDegreeFrom", "Person"),
    ("hasAlumnus", "University"),
    ("mastersDegreeFrom", "Person"),
    ("member", "Organization"),
    ("publicationAuthor", "Publication"),
    ("subOrganizationOf", "Organization"),
    ("teacherOf", "Faculty"),
    ("teachingAssistantOf", "TeachingAssistant"),
    ("undergraduateDegreeFrom", "Person"),
];

/// `rdfs:range` of the same.
pub const RANGE: &[(&str, &str)] = &[
    ("advisor", "Professor"),
    ("degreeFrom", "University"),
    ("doctoralDegreeFrom", "University"),
    ("hasAlumnus", "Person"),
    ("mastersDegreeFrom", "University"),
    ("member", "Person"),
    ("publicationAuthor", "Person"),
    ("subOrganizationOf", "Organization"),
    ("teacherOf", "Course"),
    ("teachingAssistantOf", "Course"),
    ("undergraduateDegreeFrom", "University"),
];

/// Terms by number, so the rules join on integers.
#[derive(Default)]
struct Dictionary {
    terms: Vec<Term>,
    ids: HashMap<Term, u32>,
}

impl Dictionary {
    fn id(&mut self, term: Term) -> u32 {
        if let Some(&i) = self.ids.get(&term) {
            return i;
        }
        let i = self.terms.len() as u32;
        self.terms.push(term.clone());
        self.ids.insert(term, i);
        i
    }

    fn ub(&mut self, local: &str) -> u32 {
        self.id(NamedNode::new_unchecked(format!("{UB}{local}")).into())
    }
}

/// The closure of a relation given as pairs: for each element, everything above it.
fn closure(pairs: &[(u32, u32)]) -> HashMap<u32, Vec<u32>> {
    let mut direct: HashMap<u32, Vec<u32>> = HashMap::new();
    for &(a, b) in pairs {
        direct.entry(a).or_default().push(b);
    }
    let mut out = HashMap::new();
    for &a in direct.keys() {
        let mut seen = HashSet::new();
        let mut stack = direct[&a].clone();
        while let Some(b) = stack.pop() {
            if seen.insert(b) {
                stack.extend(direct.get(&b).into_iter().flatten().copied());
            }
        }
        let mut above: Vec<u32> = seen.into_iter().collect();
        above.sort_unstable();
        out.insert(a, above);
    }
    out
}

/// `raw` and every triple the rules derive from it: `raw` first, in its order, then the derived
/// triples in the order the rounds of the fixpoint found them.
#[must_use]
pub fn materialise(raw: &[Triple]) -> Vec<Triple> {
    let mut d = Dictionary::default();
    let rdf_type = d.id(NamedNode::new_unchecked(RDF_TYPE).into());
    let pairs = |d: &mut Dictionary, table: &[(&str, &str)]| -> Vec<(u32, u32)> {
        table.iter().map(|(a, b)| (d.ub(a), d.ub(b))).collect()
    };
    let subclass = closure(&pairs(&mut d, SUBCLASS));
    let subproperty = closure(&pairs(&mut d, SUBPROPERTY));
    let mut inverse: HashMap<u32, Vec<u32>> = HashMap::new();
    for (a, b) in pairs(&mut d, INVERSE) {
        inverse.entry(a).or_default().push(b);
        inverse.entry(b).or_default().push(a);
    }
    let transitive: HashSet<u32> = TRANSITIVE.iter().map(|p| d.ub(p)).collect();
    let domain: HashMap<u32, u32> = pairs(&mut d, DOMAIN).into_iter().collect();
    let range: HashMap<u32, u32> = pairs(&mut d, RANGE).into_iter().collect();
    let defined: Vec<(u32, Option<u32>, u32, u32)> = DEFINED
        .iter()
        .map(|(c, conj, p, f)| {
            (
                d.ub(c),
                (!conj.is_empty()).then(|| d.ub(conj)),
                d.ub(p),
                d.ub(f),
            )
        })
        .collect();

    let mut facts: Vec<(u32, u32, u32)> = Vec::with_capacity(raw.len() * 2);
    let mut seen: HashSet<(u32, u32, u32)> = HashSet::with_capacity(raw.len() * 2);
    for t in raw {
        let f = (
            d.id(Term::from(t.subject.clone())),
            d.id(t.predicate.clone().into()),
            d.id(t.object.clone()),
        );
        if seen.insert(f) {
            facts.push(f);
        }
    }
    let is_resource = |d: &Dictionary, i: u32| !matches!(d.terms[i as usize], Term::Literal(_));

    loop {
        let mut types: HashMap<u32, HashSet<u32>> = HashMap::new();
        let mut out_edges: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
        for &(s, p, o) in &facts {
            if p == rdf_type {
                types.entry(s).or_default().insert(o);
            } else if transitive.contains(&p) {
                out_edges.entry((s, p)).or_default().push(o);
            }
        }
        let has = |x: u32, c: u32| types.get(&x).is_some_and(|t| t.contains(&c));
        let mut new = Vec::new();
        for &(s, p, o) in &facts {
            if p == rdf_type {
                for &c in subclass.get(&o).into_iter().flatten() {
                    new.push((s, rdf_type, c));
                }
                continue;
            }
            for &q in subproperty.get(&p).into_iter().flatten() {
                new.push((s, q, o));
            }
            if is_resource(&d, o) {
                for &q in inverse.get(&p).into_iter().flatten() {
                    new.push((o, q, s));
                }
                if let Some(&c) = range.get(&p) {
                    new.push((o, rdf_type, c));
                }
            }
            if let Some(&c) = domain.get(&p) {
                new.push((s, rdf_type, c));
            }
            if transitive.contains(&p) {
                for &z in out_edges.get(&(o, p)).into_iter().flatten() {
                    new.push((s, p, z));
                }
            }
            for &(class, conjunct, property, filler) in &defined {
                if p == property && conjunct.is_none_or(|c| has(s, c)) && has(o, filler) {
                    new.push((s, rdf_type, class));
                }
            }
        }
        let before = facts.len();
        for f in new {
            if seen.insert(f) {
                facts.push(f);
            }
        }
        if facts.len() == before {
            break;
        }
    }

    facts
        .into_iter()
        .map(|(s, p, o)| {
            let subject = match &d.terms[s as usize] {
                Term::NamedNode(n) => n.clone(),
                other => unreachable!("UBA's subjects are IRIs: {other}"),
            };
            let Term::NamedNode(predicate) = &d.terms[p as usize] else {
                unreachable!("a predicate is an IRI")
            };
            Triple::new(subject, predicate.clone(), d.terms[o as usize].clone())
        })
        .collect()
}
