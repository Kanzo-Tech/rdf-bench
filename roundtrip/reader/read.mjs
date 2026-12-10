// The reference reader of a graph graphar-rdf wrote: `@kanzo-tech/graphar` attaches it to DuckDB
// (`@duckdb/node-api`, native, the local files read by path), `@kanzo-tech/graphar/rdf` reads it as
// RDF through its `mapping.ttl`, and every triple is `rdf(graph).match()`'s SQL, run by DuckDB. The
// triples are written as N-Triples, for run.py to compare with the input as it compares every
// processor's output.
//
//   node reader/read.mjs <graph-dir> <out.nt>
//
// Prints one JSON object: the rows read, and the seconds of the read alone (attach, mapping, the
// query run and its rows fetched; not the N-Triples written after).
import { readdirSync } from 'node:fs';
import { open } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { DuckDBInstance } from '@duckdb/node-api';
import { attach } from '@kanzo-tech/graphar';
import { TRIPLE_COLUMNS, rdf } from '@kanzo-tech/graphar/rdf';
import { DataFactory, Writer } from 'n3';

const [dir, out] = process.argv.slice(2);
if (!dir || !out) throw new Error('usage: node read.mjs <graph-dir> <out.nt>');
const root = resolve(dir);
const entry = readdirSync(root).find((f) => f.endsWith('.graph.yml'));
if (!entry) throw new Error(`${root}: no graph document`);

const start = performance.now();
const db = await DuckDBInstance.create(':memory:');
const connection = await db.connect();
/** The connection as the package's `Engine`: an answer in columns. */
const engine = {
  async query(sql) {
    const reader = await connection.runAndReadAll(sql);
    const columns = reader.getColumnsObjectJS();
    return { numRows: reader.currentRowCount, getChild: (name) => (name in columns ? { get: (i) => columns[name][i] } : null) };
  },
};
const graph = await attach(engine, 'g', (paths) => paths.map((p) => join(root, p)), { entry });
const view = await rdf(graph);
if (view === null) throw new Error(`${entry} names no mapping`);
const reader = await connection.runAndReadAll(view.match().sql);
const rows = reader.getRowsJS();
const seconds = (performance.now() - start) / 1000;

const { namedNode, blankNode, literal, quad } = DataFactory;
const at = Object.fromEntries(reader.columnNames().map((n, i) => [n, i]));
for (const c of TRIPLE_COLUMNS) if (!(c in at)) throw new Error(`the SQL answers no column ${c}`);
const node = (v) => (v.startsWith('_:') ? blankNode(v.slice(2)) : namedNode(v));
const file = await open(out, 'w');
const writer = new Writer({ format: 'N-Triples' });
for (let i = 0; i < rows.length; i += 50_000) {
  const quads = rows.slice(i, i + 50_000).map((r) => {
    const [s, p, o, kind, datatype, language] = TRIPLE_COLUMNS.map((c) => r[at[c]]);
    const object =
      kind === 'IRI'
        ? namedNode(o)
        : kind === 'BlankNode'
          ? blankNode(o.slice(2))
          : language
            ? literal(o, language)
            : literal(o, datatype ? namedNode(datatype) : undefined);
    return quad(node(s), namedNode(p), object);
  });
  await file.write(writer.quadsToString(quads));
}
await file.close();
connection.closeSync();
console.log(JSON.stringify({ read: rows.length, seconds }));
