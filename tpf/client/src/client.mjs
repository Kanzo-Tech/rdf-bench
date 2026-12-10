// One client of the concurrency runs, in a process of its own: it gets ready (Comunica's engine
// built, or DuckDB started), says `ready`, waits for a line on stdin, then runs the whole workload
// once as one session — GAR attaches the graph once, Comunica keeps one engine — and prints what it
// counted and how long it took, as one line of JSON. A query that fails ends the run with
// `{"error": ..., "query": ...}` on that line, and the client exits 1; a client killed from outside
// writes nothing, and the bench says why from its exit (../src/bench.mjs, `answer`).
//
//   node src/client.mjs tpf|gar <base-url> [workload]
import { createInterface } from 'node:readline';
import { Engine, open, sql } from './gar.mjs';
import { QueryEngine, count, sparql } from './tpf.mjs';
import { queries as workloadQueries } from './workload.mjs';

const [approach, base, workload = 'lubm'] = process.argv.slice(2);
const queries = workloadQueries(workload);
const engine = approach === 'tpf' ? new QueryEngine() : new Engine();
if (approach === 'gar') await engine.version();
console.log('ready');
const lines = createInterface({ input: process.stdin })[Symbol.asyncIterator]();
await lines.next();

const start = performance.now();
const rows = {};
let query = null;
try {
  if (approach === 'tpf') {
    for (const q of queries) {
      query = q.name;
      rows[q.name] = (await count(engine, base, sparql(q))).rows;
    }
  } else {
    query = 'attach';
    const graph = await open(engine, base);
    for (const q of queries) {
      query = q.name;
      rows[q.name] = (await engine.count(sql(graph, q))).rows;
    }
    engine.close();
  }
} catch (e) {
  console.log(JSON.stringify({ error: `${query}: ${e?.message ?? e}`, query }));
  process.exit(1);
}
console.log(JSON.stringify({ rows, ms: performance.now() - start }));
process.exit(0);
