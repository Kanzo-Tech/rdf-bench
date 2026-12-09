// GAR: the N-Triples of one scale written as Apache GraphAr by graphar-rdf, through
// `@kanzo-tech/graphar/write` (graphar-rdf built for wasm32, the version the reader is), under the
// workload's SHACL shapes, chunks of 2^16 rows as in `formats/`.
//
//   node src/write-gar.mjs <dir>      reads <dir>/data.nt and <dir>/shapes.ttl, writes <dir>/gar/
//
// The writer takes the triples grouped by subject; they are grouped here, the subjects in IRI
// order, as graphar-rdf's own `grouped()` orders them.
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

const bySubject = new Map();
for (const q of new Parser({ format: 'N-Triples' }).parse(await readFile(join(dir, 'data.nt'), 'utf8'))) {
  const s = q.subject.value;
  let group = bySubject.get(s);
  if (!group) bySubject.set(s, (group = []));
  group.push(q);
}
const subjects = [...bySubject.keys()].sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
function* triples() {
  for (const s of subjects) yield* bySubject.get(s);
}

await rm(out, { recursive: true, force: true });
const start = performance.now();
const written = await write(
  async (path, bytes) => {
    const file = join(out, path);
    await mkdir(dirname(file), { recursive: true });
    await writeFile(file, bytes);
  },
  { rdf: { shapes: { syntax: 'shacl', text: await readFile(join(dir, 'shapes.ttl'), 'utf8') }, triples: triples() } },
  { name: 'lubm', chunkSize: 1 << 16 },
);
console.log(JSON.stringify({ ...written, seconds: (performance.now() - start) / 1000 }));
