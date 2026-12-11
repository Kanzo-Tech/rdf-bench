//! UBA 1.7, the Univ-Bench Artificial data generator of LUBM (Guo, Pan and Heflin, *LUBM: A
//! benchmark for OWL knowledge base systems*, J. Web Semantics 3(2), 2005), ported to Rust from
//! its `edu.lehigh.swat.bench.uba.Generator`: the same classes, properties, ranges and ratios,
//! the same draws from `java.util.Random` in the same order, seeded per university as UBA seeds
//! it, so a university is the one UBA writes. What it writes as OWL (RDF/XML), one file per
//! department, is emitted here as the triples that RDF/XML denotes.
//!
//! What is not carried over: the log file, the per-file `owl:Ontology` header (an `rdfs:comment`
//! and an `owl:imports` about the file's own relative IRI, which is not data about the
//! university), and the DAML writer.

use oxrdf::{Literal, NamedNode, Triple};

/// The ontology the data is written in, as UBA's `-onto` names it and the LUBM queries use it.
pub const UB: &str = "http://swat.cse.lehigh.edu/onto/univ-bench.owl#";
/// `rdf:type`.
pub const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";

/// `java.util.Random`: a 48-bit linear congruential generator, exactly as the JDK specifies it,
/// because UBA's data is the sequence of its draws.
pub struct JavaRandom {
    seed: u64,
}

impl JavaRandom {
    const MULTIPLIER: u64 = 0x5_DEEC_E66D;
    const ADDEND: u64 = 0xB;
    const MASK: u64 = (1 << 48) - 1;

    /// `new Random(seed)`, and `setSeed(seed)`.
    pub fn new(seed: i64) -> Self {
        Self {
            seed: (seed as u64 ^ Self::MULTIPLIER) & Self::MASK,
        }
    }

    fn next(&mut self, bits: u32) -> i32 {
        self.seed = self
            .seed
            .wrapping_mul(Self::MULTIPLIER)
            .wrapping_add(Self::ADDEND)
            & Self::MASK;
        (self.seed >> (48 - bits)) as u32 as i32
    }

    /// `nextInt(bound)`: uniform in `0..bound`, with the JDK's rejection of the biased tail.
    pub fn next_int(&mut self, bound: i32) -> i32 {
        assert!(bound > 0, "bound must be positive");
        let mut r = self.next(31);
        let m = bound - 1;
        if bound & m == 0 {
            return ((i64::from(bound) * i64::from(r)) >> 31) as i32;
        }
        let mut u = r;
        loop {
            r = u % bound;
            if u.wrapping_sub(r).wrapping_add(m) < 0 {
                u = self.next(31);
            } else {
                return r;
            }
        }
    }
}

// The classes, by UBA's indices (`Generator.CS_C_*`), and their names.
const UNIV: usize = 0;
const DEPT: usize = 1;
const FACULTY: usize = 2;
const PROF: usize = 3;
const FULLPROF: usize = 4;
const ASSOPROF: usize = 5;
const ASSTPROF: usize = 6;
const LECTURER: usize = 7;
const STUDENT: usize = 8;
const UNDERSTUD: usize = 9;
const GRADSTUD: usize = 10;
const TA: usize = 11;
const RA: usize = 12;
const COURSE: usize = 13;
const GRADCOURSE: usize = 14;
const PUBLICATION: usize = 15;
const RESEARCH: usize = 17;
const RESEARCHGROUP: usize = 18;
const CLASS_NUM: usize = 19;

const CLASS_TOKEN: [&str; CLASS_NUM] = [
    "University",
    "Department",
    "Faculty",
    "Professor",
    "FullProfessor",
    "AssociateProfessor",
    "AssistantProfessor",
    "Lecturer",
    "Student",
    "UndergraduateStudent",
    "GraduateStudent",
    "TeachingAssistant",
    "ResearchAssistant",
    "Course",
    "GraduateCourse",
    "Publication",
    "Chair",
    "Research",
    "ResearchGroup",
];

/// `CLASS_INFO[i][INDEX_SUPER]`: the class whose instances UBA also counts an instance of `i`
/// among (its own bookkeeping, not the ontology's hierarchy).
const SUPER: [Option<usize>; CLASS_NUM] = [
    None,
    None,
    None,
    Some(FACULTY),
    Some(PROF),
    Some(PROF),
    Some(PROF),
    Some(FACULTY),
    None,
    Some(STUDENT),
    Some(STUDENT),
    None,
    None,
    None,
    None,
    None,
    None,
    None,
    None,
];

// UBA's restrictions for data generation, by their names in `Generator`.
const UNDER_COURSE_NUM: i32 = 100;
const GRAD_COURSE_NUM: i32 = 100;
const UNIV_NUM: i32 = 1000;
const RESEARCH_NUM: i32 = 30;
const DEPT_MIN: i32 = 15;
const DEPT_MAX: i32 = 25;
const FULLPROF_PUB_MIN: i32 = 15;
const FULLPROF_PUB_MAX: i32 = 20;
const ASSOPROF_PUB_MIN: i32 = 10;
const ASSOPROF_PUB_MAX: i32 = 18;
const ASSTPROF_PUB_MIN: i32 = 5;
const ASSTPROF_PUB_MAX: i32 = 10;
const GRADSTUD_PUB_MIN: i32 = 0;
const GRADSTUD_PUB_MAX: i32 = 5;
const LEC_PUB_MIN: i32 = 0;
const LEC_PUB_MAX: i32 = 5;
const FACULTY_COURSE_MIN: i32 = 1;
const FACULTY_COURSE_MAX: i32 = 2;
const FACULTY_GRADCOURSE_MIN: i32 = 1;
const FACULTY_GRADCOURSE_MAX: i32 = 2;
const UNDERSTUD_COURSE_MIN: i32 = 2;
const UNDERSTUD_COURSE_MAX: i32 = 4;
const GRADSTUD_COURSE_MIN: i32 = 1;
const GRADSTUD_COURSE_MAX: i32 = 3;
const RESEARCHGROUP_MIN: i32 = 10;
const RESEARCHGROUP_MAX: i32 = 20;
const FULLPROF_MIN: i32 = 7;
const FULLPROF_MAX: i32 = 10;
const ASSOPROF_MIN: i32 = 10;
const ASSOPROF_MAX: i32 = 14;
const ASSTPROF_MIN: i32 = 8;
const ASSTPROF_MAX: i32 = 11;
const LEC_MIN: i32 = 5;
const LEC_MAX: i32 = 7;
const R_UNDERSTUD_FACULTY_MIN: i32 = 8;
const R_UNDERSTUD_FACULTY_MAX: i32 = 14;
const R_GRADSTUD_FACULTY_MIN: i32 = 3;
const R_GRADSTUD_FACULTY_MAX: i32 = 4;
const R_GRADSTUD_TA_MIN: i32 = 4;
const R_GRADSTUD_TA_MAX: i32 = 5;
const R_GRADSTUD_RA_MIN: i32 = 3;
const R_GRADSTUD_RA_MAX: i32 = 4;
const R_UNDERSTUD_ADVISOR: i32 = 5;
const R_GRADSTUD_ADVISOR: i32 = 1;

#[derive(Clone, Copy, Default)]
struct Instances {
    num: i32,
    total: i32,
    count: i32,
}

struct Publication {
    id: String,
    name: String,
    authors: Vec<String>,
}

/// The generator's state, as `Generator`'s fields hold it.
struct Generator {
    random: JavaRandom,
    instances: [Instances; CLASS_NUM],
    under_courses: Vec<i32>,
    grad_courses: Vec<i32>,
    remaining_under_courses: Vec<i32>,
    remaining_grad_courses: Vec<i32>,
    publications: Vec<Publication>,
    chair: i32,
    out: Vec<Triple>,
}

/// The triples UBA 1.7 writes for `universities` universities from index 0, with seed 0 (its
/// defaults: `-univ N -index 0 -seed 0`), in the order it writes them; a triple it writes twice
/// (a university's type, stated wherever it is named) once.
#[must_use]
pub fn generate(universities: u32) -> Vec<Triple> {
    let mut g = Generator {
        random: JavaRandom::new(0),
        instances: [Instances::default(); CLASS_NUM],
        under_courses: Vec::new(),
        grad_courses: Vec::new(),
        remaining_under_courses: Vec::new(),
        remaining_grad_courses: Vec::new(),
        publications: Vec::new(),
        chair: 0,
        out: Vec::new(),
    };
    // `start`: the universities' count begins at the start index.
    g.instances[UNIV].num = universities as i32;
    g.instances[UNIV].count = 0;
    for i in 0..universities {
        g.univ(i as i32);
    }
    let mut seen = std::collections::HashSet::new();
    g.out.retain(|t| seen.insert(t.clone()));
    g.out
}

/// The triples UBA 1.7 writes for university `index` alone: what [`generate`] writes for it, since
/// UBA seeds each university by its index and names other universities from a fixed range. Lets a
/// generator spread over workers make each university where it is needed.
#[must_use]
pub fn generate_university(index: u32) -> Vec<Triple> {
    let mut g = Generator {
        random: JavaRandom::new(0),
        instances: [Instances::default(); CLASS_NUM],
        under_courses: Vec::new(),
        grad_courses: Vec::new(),
        remaining_under_courses: Vec::new(),
        remaining_grad_courses: Vec::new(),
        publications: Vec::new(),
        chair: 0,
        out: Vec::new(),
    };
    g.instances[UNIV].num = index as i32 + 1;
    g.instances[UNIV].count = index as i32;
    g.univ(index as i32);
    let mut seen = std::collections::HashSet::new();
    g.out.retain(|t| seen.insert(t.clone()));
    g.out
}

fn ub(local: &str) -> NamedNode {
    NamedNode::new_unchecked(format!("{UB}{local}"))
}

fn iri(text: &str) -> NamedNode {
    NamedNode::new_unchecked(text)
}

impl Generator {
    // --- The writer (`OwlWriter`), as the triples its RDF/XML denotes. ---------------------------

    /// `startSection(class, id)`: `<ub:Class rdf:about="id">`.
    fn start_section(&mut self, class: usize, id: &str) {
        self.out
            .push(Triple::new(iri(id), iri(RDF_TYPE), ub(CLASS_TOKEN[class])));
    }

    /// `startAboutSection(class, id)`: `<rdf:Description rdf:about="id">` and its `rdf:type`.
    fn start_about_section(&mut self, class: usize, id: &str) {
        self.start_section(class, id);
    }

    /// `addProperty(property, value, isResource)`, of the subject of the open section.
    fn literal(&mut self, subject: &str, property: &str, value: String) {
        self.out.push(Triple::new(
            iri(subject),
            ub(property),
            Literal::new_simple_literal(value),
        ));
    }

    fn resource(&mut self, subject: &str, property: &str, value: &str) {
        self.out
            .push(Triple::new(iri(subject), ub(property), iri(value)));
    }

    /// `addProperty(property, valueClass, valueId)`: the value as a typed node inside the
    /// property element, `<ub:p><ub:Class rdf:about="valueId"/></ub:p>`.
    fn typed(&mut self, subject: &str, property: &str, class: usize, value: &str) {
        self.resource(subject, property, value);
        self.out.push(Triple::new(
            iri(value),
            iri(RDF_TYPE),
            ub(CLASS_TOKEN[class]),
        ));
    }

    // --- `Generator` ------------------------------------------------------------------------------

    fn range(&mut self, min: i32, max: i32) -> i32 {
        min + self.random.next_int(max - min + 1)
    }

    /// `_generateUniv`.
    fn univ(&mut self, index: i32) {
        // `seed_ = baseSeed_ * (Integer.MAX_VALUE + 1) + index`, with base seed 0.
        self.random = JavaRandom::new(i64::from(index));
        self.instances[DEPT].num = self.range(DEPT_MIN, DEPT_MAX);
        self.instances[DEPT].count = 0;
        for i in 0..self.instances[DEPT].num {
            self.dept(index, i);
        }
    }

    /// `_generateDept`: one department, one file.
    fn dept(&mut self, univ_index: i32, index: i32) {
        self.set_instance_info();
        self.under_courses.clear();
        self.grad_courses.clear();
        self.remaining_under_courses = (0..UNDER_COURSE_NUM).collect();
        self.remaining_grad_courses = (0..GRAD_COURSE_NUM).collect();
        self.publications.clear();

        self.chair = self.random.next_int(self.instances[FULLPROF].total);

        if index == 0 {
            self.section(UNIV, univ_index);
        }
        self.section(DEPT, index);
        for i in DEPT + 1..CLASS_NUM {
            self.instances[i].count = 0;
            for j in 0..self.instances[i].num {
                self.section(i, j);
            }
        }

        // `_generatePublications`, `_generateCourses`, `_generateRaTa`.
        let publications = std::mem::take(&mut self.publications);
        for p in &publications {
            self.start_section(PUBLICATION, &p.id);
            self.literal(&p.id, "name", p.name.clone());
            for a in &p.authors {
                self.resource(&p.id, "publicationAuthor", a);
            }
        }
        self.publications = publications;
        for c in self.under_courses.clone() {
            let id = self.id(COURSE, c);
            self.start_section(COURSE, &id);
            self.literal(&id, "name", relative_name(COURSE, c));
        }
        for c in self.grad_courses.clone() {
            let id = self.id(GRADCOURSE, c);
            self.start_section(GRADCOURSE, &id);
            self.literal(&id, "name", relative_name(GRADCOURSE, c));
        }
        self.ra_ta();
    }

    /// `_setInstanceInfo`: the department's numbers of each class.
    fn set_instance_info(&mut self) {
        for i in 0..CLASS_NUM {
            let num = match i {
                UNIV | DEPT => self.instances[i].num,
                FULLPROF => self.range(FULLPROF_MIN, FULLPROF_MAX),
                ASSOPROF => self.range(ASSOPROF_MIN, ASSOPROF_MAX),
                ASSTPROF => self.range(ASSTPROF_MIN, ASSTPROF_MAX),
                LECTURER => self.range(LEC_MIN, LEC_MAX),
                UNDERSTUD => {
                    let f = self.instances[FACULTY].total;
                    self.range(R_UNDERSTUD_FACULTY_MIN * f, R_UNDERSTUD_FACULTY_MAX * f)
                }
                GRADSTUD => {
                    let f = self.instances[FACULTY].total;
                    self.range(R_GRADSTUD_FACULTY_MIN * f, R_GRADSTUD_FACULTY_MAX * f)
                }
                TA => {
                    let g = self.instances[GRADSTUD].total;
                    self.range(g / R_GRADSTUD_TA_MAX, g / R_GRADSTUD_TA_MIN)
                }
                RA => {
                    let g = self.instances[GRADSTUD].total;
                    self.range(g / R_GRADSTUD_RA_MAX, g / R_GRADSTUD_RA_MIN)
                }
                RESEARCHGROUP => self.range(RESEARCHGROUP_MIN, RESEARCHGROUP_MAX),
                _ => 0,
            };
            self.instances[i].num = num;
            self.instances[i].total = num;
            let mut sub = i;
            while let Some(sup) = SUPER[sub] {
                self.instances[sup].total += num;
                sub = sup;
            }
        }
    }

    /// `_generateASection`.
    fn section(&mut self, class: usize, index: i32) {
        // `_updateCount`
        self.instances[class].count += 1;
        let mut sub = class;
        while let Some(sup) = SUPER[sub] {
            self.instances[sup].count += 1;
            sub = sup;
        }
        match class {
            UNIV => {
                let id = self.id(UNIV, index);
                self.start_section(UNIV, &id);
                self.literal(&id, "name", relative_name(UNIV, index));
            }
            DEPT => {
                let id = self.id(DEPT, index);
                self.start_section(DEPT, &id);
                self.literal(&id, "name", relative_name(DEPT, index));
                let univ = self.id(UNIV, self.instances[UNIV].count - 1);
                self.typed(&id, "subOrganizationOf", UNIV, &univ);
            }
            FULLPROF => {
                let id = self.id(FULLPROF, index);
                self.start_section(FULLPROF, &id);
                self.prof(&id, FULLPROF, index);
                if index == self.chair {
                    let dept = self.dept_id();
                    self.resource(&id, "headOf", &dept);
                }
                self.faculty_publications(&id, FULLPROF_PUB_MIN, FULLPROF_PUB_MAX);
            }
            ASSOPROF => {
                let id = self.id(ASSOPROF, index);
                self.start_section(ASSOPROF, &id);
                self.prof(&id, ASSOPROF, index);
                self.faculty_publications(&id, ASSOPROF_PUB_MIN, ASSOPROF_PUB_MAX);
            }
            ASSTPROF => {
                let id = self.id(ASSTPROF, index);
                self.start_section(ASSTPROF, &id);
                self.prof(&id, ASSTPROF, index);
                self.faculty_publications(&id, ASSTPROF_PUB_MIN, ASSTPROF_PUB_MAX);
            }
            LECTURER => {
                let id = self.id(LECTURER, index);
                self.start_section(LECTURER, &id);
                self.faculty(&id, LECTURER, index);
                self.faculty_publications(&id, LEC_PUB_MIN, LEC_PUB_MAX);
            }
            UNDERSTUD => self.undergraduate(index),
            GRADSTUD => self.graduate(index),
            RESEARCHGROUP => {
                let id = self.id(RESEARCHGROUP, index);
                self.start_section(RESEARCHGROUP, &id);
                let dept = self.dept_id();
                self.resource(&id, "subOrganizationOf", &dept);
            }
            // Faculty, Professor and Student have no instances of their own; teaching and
            // research assistants are written by `_generateRaTa`; courses and publications after
            // the people who name them.
            _ => {}
        }
    }

    /// `_generateAFaculty_a`.
    fn faculty(&mut self, id: &str, class: usize, index: i32) {
        self.literal(id, "name", relative_name(class, index));
        let n = self.range(FACULTY_COURSE_MIN, FACULTY_COURSE_MAX);
        for _ in 0..n {
            let c = self.assign_course(false);
            let course = self.id(COURSE, c);
            self.resource(id, "teacherOf", &course);
        }
        let n = self.range(FACULTY_GRADCOURSE_MIN, FACULTY_GRADCOURSE_MAX);
        for _ in 0..n {
            let c = self.assign_course(true);
            let course = self.id(GRADCOURSE, c);
            self.resource(id, "teacherOf", &course);
        }
        for degree in [
            "undergraduateDegreeFrom",
            "mastersDegreeFrom",
            "doctoralDegreeFrom",
        ] {
            let u = self.random.next_int(UNIV_NUM);
            let univ = self.id(UNIV, u);
            self.typed(id, degree, UNIV, &univ);
        }
        let dept = self.dept_id();
        self.resource(id, "worksFor", &dept);
        let email = self.email(class, index);
        self.literal(id, "emailAddress", email);
        self.literal(id, "telephone", "xxx-xxx-xxxx".to_owned());
    }

    /// `_generateAProf_a`.
    fn prof(&mut self, id: &str, class: usize, index: i32) {
        self.faculty(id, class, index);
        let r = self.random.next_int(RESEARCH_NUM);
        self.literal(id, "researchInterest", relative_name(RESEARCH, r));
    }

    /// `_AssignCourse` and `_AssignGraduateCourse`: the next course of the department's pool.
    fn assign_course(&mut self, graduate: bool) -> i32 {
        let remaining = if graduate {
            self.remaining_grad_courses.len()
        } else {
            self.remaining_under_courses.len()
        } as i32;
        // UBA: "this line, although overriden by the next one, is deliberately kept to guarantee
        // identical random number generation to the previous version."
        let _ = self.range(0, remaining - 1);
        let pos = 0; // fetch courses in sequence
        let (pool, given) = if graduate {
            (&mut self.remaining_grad_courses, &mut self.grad_courses)
        } else {
            (&mut self.remaining_under_courses, &mut self.under_courses)
        };
        let course = pool.remove(pos);
        given.push(course);
        course
    }

    /// `_assignFacultyPublications`.
    fn faculty_publications(&mut self, author: &str, min: i32, max: i32) {
        let n = self.range(min, max);
        for i in 0..n {
            self.publications.push(Publication {
                id: format!("{author}/{}{i}", CLASS_TOKEN[PUBLICATION]),
                name: relative_name(PUBLICATION, i),
                authors: vec![author.to_owned()],
            });
        }
    }

    /// `_assignGraduateStudentPublications`.
    fn graduate_publications(&mut self, author: &str, min: i32, max: i32) {
        let n = self.range(min, max);
        let list = self.random_list(n, 0, self.publications.len() as i32 - 1);
        for p in list {
            self.publications[p as usize]
                .authors
                .push(author.to_owned());
        }
    }

    /// `_generateAStudent_a`.
    fn student(&mut self, id: &str, class: usize, index: i32) {
        self.literal(id, "name", relative_name(class, index));
        let dept = self.dept_id();
        self.resource(id, "memberOf", &dept);
        let email = self.email(class, index);
        self.literal(id, "emailAddress", email);
        self.literal(id, "telephone", "xxx-xxx-xxxx".to_owned());
    }

    /// `_generateAnUndergraduateStudent`.
    fn undergraduate(&mut self, index: i32) {
        let id = self.id(UNDERSTUD, index);
        self.start_section(UNDERSTUD, &id);
        self.student(&id, UNDERSTUD, index);
        let n = self.range(UNDERSTUD_COURSE_MIN, UNDERSTUD_COURSE_MAX);
        let list = self.random_list(n, 0, self.under_courses.len() as i32 - 1);
        for i in list {
            let course = self.id(COURSE, self.under_courses[i as usize]);
            self.resource(&id, "takesCourse", &course);
        }
        if self.random.next_int(R_UNDERSTUD_ADVISOR) == 0 {
            let advisor = self.select_advisor();
            self.resource(&id, "advisor", &advisor);
        }
    }

    /// `_generateAGradudateStudent` (sic).
    fn graduate(&mut self, index: i32) {
        let id = self.id(GRADSTUD, index);
        self.start_section(GRADSTUD, &id);
        self.student(&id, GRADSTUD, index);
        let n = self.range(GRADSTUD_COURSE_MIN, GRADSTUD_COURSE_MAX);
        let list = self.random_list(n, 0, self.grad_courses.len() as i32 - 1);
        for i in list {
            let course = self.id(GRADCOURSE, self.grad_courses[i as usize]);
            self.resource(&id, "takesCourse", &course);
        }
        let u = self.random.next_int(UNIV_NUM);
        let univ = self.id(UNIV, u);
        self.typed(&id, "undergraduateDegreeFrom", UNIV, &univ);
        if self.random.next_int(R_GRADSTUD_ADVISOR) == 0 {
            let advisor = self.select_advisor();
            self.resource(&id, "advisor", &advisor);
        }
        self.graduate_publications(&id, GRADSTUD_PUB_MIN, GRADSTUD_PUB_MAX);
    }

    /// `_selectAdvisor`: a professor of the department, of a type drawn first.
    fn select_advisor(&mut self) -> String {
        let class = self.range(FULLPROF as i32, ASSTPROF as i32) as usize;
        let index = self.random.next_int(self.instances[class].total);
        self.id(class, index)
    }

    /// `_generateRaTa`: graduate students made teaching assistants of an undergraduate course
    /// each, and research assistants.
    fn ra_ta(&mut self) {
        let (tas, ras) = (self.instances[TA].total, self.instances[RA].total);
        let list = self.random_list(tas + ras, 0, self.instances[GRADSTUD].total - 1);
        let courses = self.random_list(tas, 0, self.under_courses.len() as i32 - 1);
        let mut i = 0;
        while i < courses.len() {
            let student = self.id(GRADSTUD, list[i]);
            self.start_about_section(TA, &student);
            let course = self.id(COURSE, self.under_courses[courses[i] as usize]);
            self.resource(&student, "teachingAssistantOf", &course);
            i += 1;
        }
        while i < list.len() {
            let student = self.id(GRADSTUD, list[i]);
            self.start_about_section(RA, &student);
            i += 1;
        }
    }

    /// `_getRandomList`: `num` distinct values of `min..=max`, in the order drawn.
    fn random_list(&mut self, num: i32, min: i32, max: i32) -> Vec<i32> {
        let mut tmp: Vec<i32> = (min..=max).collect();
        let mut list = Vec::with_capacity(num.max(0) as usize);
        for _ in 0..num {
            let pos = self.range(0, tmp.len() as i32 - 1) as usize;
            list.push(tmp.remove(pos));
        }
        list
    }

    /// `_getId`.
    fn id(&self, class: usize, index: i32) -> String {
        match class {
            UNIV => format!("http://www.{}.edu", relative_name(UNIV, index)),
            DEPT => format!(
                "http://www.{}.{}.edu",
                relative_name(DEPT, index),
                relative_name(UNIV, self.instances[UNIV].count - 1)
            ),
            _ => format!("{}/{}", self.dept_id(), relative_name(class, index)),
        }
    }

    fn dept_id(&self) -> String {
        self.id(DEPT, self.instances[DEPT].count - 1)
    }

    /// `_getEmail`, for a person.
    fn email(&self, class: usize, index: i32) -> String {
        format!(
            "{}@{}.{}.edu",
            relative_name(class, index),
            relative_name(DEPT, self.instances[DEPT].count - 1),
            relative_name(UNIV, self.instances[UNIV].count - 1)
        )
    }
}

/// `_getRelativeName`: the class's name and the index.
fn relative_name(class: usize, index: i32) -> String {
    format!("{}{index}", CLASS_TOKEN[class])
}

#[cfg(test)]
mod tests {
    use super::JavaRandom;

    /// What a JDK 21's `java.util.Random` answers for these seeds and bounds.
    #[test]
    fn java_random() {
        let mut r = JavaRandom::new(42);
        let got: Vec<i32> = (0..5).map(|_| r.next_int(10)).collect();
        assert_eq!(got, [0, 3, 8, 4, 0]);
        let mut r = JavaRandom::new(0);
        assert_eq!(r.next_int(11), 0);
        let mut r = JavaRandom::new(7);
        let got: Vec<i32> = (0..5).map(|_| r.next_int(1000)).collect();
        assert_eq!(got, [236, 164, 485, 44, 380]);
        assert_eq!((r.next_int(16), r.next_int(1)), (7, 0));
    }
}
