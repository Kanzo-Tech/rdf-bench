// The workloads, one definition each that both clients compile. Terms: `?x` a variable, a string
// an IRI, `{ value, datatype }` a literal (no datatype: a simple literal).
//
// - `lubm`: the six accesses of `formats/` (formats/src/queries.rs), as triple patterns, and BGPs
//   after LUBM's queries (Guo, Pan and Heflin 2005) that need no inference, adapted to
//   `workloads/lubm`'s vocabulary.
// - `lubm-uba`: `workloads/lubm-uba/queries.json`, the file its generator checks against LUBM's
//   answers: the six accesses re-expressed over UBA's data, and LUBM's 14 queries as BGPs over the
//   graph with their entailments materialised.
import { readFileSync } from 'node:fs';

const UB = 'http://lubm.example.org/';
const RDF_TYPE = 'http://www.w3.org/1999/02/22-rdf-syntax-ns#type';
const XSD_STRING = 'http://www.w3.org/2001/XMLSchema#string';
const ub = (local) => `${UB}${local}`;
const D0 = ub('University0/Department0');

const lubm = [
  // The six accesses of formats/.
  { name: 'subject', kind: 'access', patterns: [[`${D0}/Professor3`, '?p', '?o']] },
  { name: 'predicate', kind: 'access', patterns: [['?s', ub('takesCourse'), '?o']] },
  {
    name: 'predicate_object',
    kind: 'access',
    patterns: [['?s', ub('name'), { value: 'Course 5', datatype: XSD_STRING }]],
  },
  {
    name: 'date_range',
    kind: 'access',
    patterns: [['?s', ub('enrolled'), '?d']],
    filters: [{ variable: '?d', low: '2015-01-01', high: '2015-12-31', datatype: 'date' }],
  },
  { name: 'out_neighbourhood', kind: 'access', patterns: [[`${D0}/Student7`, ub('takesCourse'), '?o']] },
  { name: 'in_neighbourhood', kind: 'access', patterns: [['?s', ub('takesCourse'), `${D0}/Course5`]] },
  // LUBM Q1: the students who take one course (GraduateStudent and GraduateCourse0 in LUBM).
  {
    name: 'lubm_q1',
    kind: 'bgp',
    patterns: [
      ['?x', RDF_TYPE, ub('Student')],
      ['?x', ub('takesCourse'), `${D0}/Course0`],
    ],
  },
  // LUBM Q2 without its third edge (the workload has no undergraduateDegreeFrom): each student,
  // the department they are a member of, and its university.
  {
    name: 'lubm_q2',
    kind: 'bgp',
    patterns: [
      ['?x', RDF_TYPE, ub('Student')],
      ['?y', RDF_TYPE, ub('University')],
      ['?z', RDF_TYPE, ub('Department')],
      ['?x', ub('memberOf'), '?z'],
      ['?z', ub('subOrganizationOf'), '?y'],
    ],
  },
  // LUBM Q4: the professors of one department with three of their properties (telephone → age).
  {
    name: 'lubm_q4',
    kind: 'bgp',
    patterns: [
      ['?x', RDF_TYPE, ub('Professor')],
      ['?x', ub('worksFor'), D0],
      ['?x', ub('name'), '?y1'],
      ['?x', ub('emailAddress'), '?y2'],
      ['?x', ub('age'), '?y3'],
    ],
  },
  // LUBM Q7: the students who take a course one professor teaches.
  {
    name: 'lubm_q7',
    kind: 'bgp',
    patterns: [
      ['?x', RDF_TYPE, ub('Student')],
      ['?y', RDF_TYPE, ub('Course')],
      [`${D0}/Professor0`, ub('teacherOf'), '?y'],
      ['?x', ub('takesCourse'), '?y'],
    ],
  },
  // LUBM Q8: the students of one university's departments, with their email addresses.
  {
    name: 'lubm_q8',
    kind: 'bgp',
    patterns: [
      ['?x', RDF_TYPE, ub('Student')],
      ['?y', RDF_TYPE, ub('Department')],
      ['?x', ub('memberOf'), '?y'],
      ['?y', ub('subOrganizationOf'), ub('University0')],
      ['?x', ub('emailAddress'), '?z'],
    ],
  },
  // LUBM Q9: the triangle — a student, their advisor, and a course the advisor teaches and the
  // student takes.
  {
    name: 'lubm_q9',
    kind: 'bgp',
    patterns: [
      ['?x', RDF_TYPE, ub('Student')],
      ['?y', RDF_TYPE, ub('Professor')],
      ['?z', RDF_TYPE, ub('Course')],
      ['?x', ub('advisor'), '?y'],
      ['?y', ub('teacherOf'), '?z'],
      ['?x', ub('takesCourse'), '?z'],
    ],
  },
];

/** `workloads/lubm-uba/queries.json`, its prefixes expanded. */
function lubmUba() {
  const doc = JSON.parse(readFileSync(new URL('../../../workloads/lubm-uba/queries.json', import.meta.url), 'utf8'));
  const term = (t) => {
    if (typeof t !== 'string') return t.datatype ? { value: t.value, datatype: t.datatype } : { value: t.value };
    if (t.startsWith('?')) return t;
    const colon = t.indexOf(':');
    const ns = colon > 0 ? doc.prefixes[t.slice(0, colon)] : undefined;
    return ns ? `${ns}${t.slice(colon + 1)}` : t;
  };
  return doc.queries.map(({ name, kind, patterns, filters }) => ({
    name,
    kind,
    patterns: patterns.map((p) => p.map(term)),
    ...(filters ? { filters } : {}),
  }));
}

/** The names of the workloads. */
export const WORKLOADS = ['lubm', 'lubm-uba'];

/** The queries of workload `name`. */
/** A workload's queries; with `kind` (`access` or `bgp`), only those of that kind. */
export function queries(name, kind) {
  const all = name === 'lubm' ? lubm : name === 'lubm-uba' ? lubmUba() : null;
  if (all === null) throw new Error(`no workload ${name}: one of ${WORKLOADS.join(', ')}`);
  return kind ? all.filter((q) => q.kind === kind) : all;
}
