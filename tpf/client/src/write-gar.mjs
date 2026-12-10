// GAR: the N-Triples of one scale written as Apache GraphAr by graphar-rdf, through
// `@kanzo-tech/graphar/write` (graphar-rdf built for wasm32, the version the reader is), under the
// workload's SHACL shapes, chunks of 2^16 rows as in `formats/`.
//
//   node src/write-gar.mjs <dir>      reads <dir>/data.nt and <dir>/shapes.ttl, writes <dir>/gar/
//
// The writer takes subjects, each with its triples and the label of the shape it is typed by, and
// assumes the typing. `lubm`'s generator makes every subject for the one shape that fixes its class
// (`sh:hasValue` on `rdf:type`), so a subject's label is that shape's, by its class; the subjects in
// IRI order, as `formats/` writes them.
import { mkdir, readFile, rm, writeFile } from 'node:fs/promises';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { Parser } from 'n3';
import { initWriter, write } from '@kanzo-tech/graphar/write';

const dir = process.argv[2];
const out = join(dir, 'gar');
// Node's `fetch` refuses a `file:` URL, so the module's bytes are handed to the writer.
const pkg = fileURLToPath(new URL('../pkg/graphar_rdf_wasm_bg.wasm', import.meta.resolve('@kanzo-tech/graphar/write')));
await initWriter(await readFile(pkg));

const RDF_TYPE = 'http://www.w3.org/1999/02/22-rdf-syntax-ns#type';
const SH = 'http://www.w3.org/ns/shacl#';
const shapesText = await readFile(join(dir, 'shapes.ttl'), 'utf8');

// The class each shape fixes, and the shape's label, which graphar-rdf takes from its IRI's local
// name: the class → label of the shapes' `sh:property [ sh:path rdf:type ; sh:hasValue c ]`.
const shapeQuads = new Parser({ format: 'Turtle' }).parse(shapesText);
const objects = (s, p) => shapeQuads.filter((q) => q.subject.equals(s) && q.predicate.value === p).map((q) => q.object);
const labelOf = new Map();
for (const q of shapeQuads) {
  if (q.predicate.value !== `${SH}property`) continue;
  const path = objects(q.object, `${SH}path`)[0];
  const [cls] = objects(q.object, `${SH}hasValue`);
  if (path?.value !== RDF_TYPE || !cls) continue;
  const local = q.subject.value.split(/[/#]/).pop();
  if (labelOf.has(cls.value)) throw new Error(`two shapes fix <${cls.value}>`);
  labelOf.set(cls.value, local);
}

const bySubject = new Map();
for (const q of new Parser({ format: 'N-Triples' }).parse(await readFile(join(dir, 'data.nt'), 'utf8'))) {
  const s = q.subject.value;
  let group = bySubject.get(s);
  if (!group) bySubject.set(s, (group = []));
  group.push(q);
}
const subjects = [...bySubject.keys()].sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
function* typed() {
  for (const s of subjects) {
    const triples = bySubject.get(s);
    const labels = triples.filter((q) => q.predicate.value === RDF_TYPE).map((q) => labelOf.get(q.object.value)).filter(Boolean);
    if (labels.length !== 1) throw new Error(`<${s}>: its classes fix the types ${labels}, not one`);
    yield { label: labels[0], triples };
  }
}

await rm(out, { recursive: true, force: true });
const start = performance.now();
const written = await write(
  async (path, bytes) => {
    const file = join(out, path);
    await mkdir(dirname(file), { recursive: true });
    await writeFile(file, bytes);
  },
  { rdf: { shapes: { syntax: 'shacl', text: shapesText }, subjects: typed() } },
  { name: 'lubm', chunkSize: 1 << 16 },
);
console.log(JSON.stringify({ ...written, seconds: (performance.now() - start) / 1000 }));
