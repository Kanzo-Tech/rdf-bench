// The GAR client: `@kanzo-tech/graphar` attached to DuckDB (./gar_engine.py), every file read over
// plain HTTP from the static server and read as RDF through `@kanzo-tech/graphar/rdf`, and a query
// asked as SQL the reader compiles: a triple pattern is `rdf(graph).match(pattern).sql`, and a BGP
// the join of its patterns' queries on their shared variables, run by DuckDB in the client.
import { spawn } from 'node:child_process';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';
import { attach } from '@kanzo-tech/graphar';
import { rdf } from '@kanzo-tech/graphar/rdf';
import { DataFactory } from 'n3';

const here = fileURLToPath(new URL('.', import.meta.url));
const python = fileURLToPath(new URL('../.venv/bin/python', import.meta.url));

/** How DuckDB reads HTTP (./gar_engine.py): `fsspec` or `httpfs`, from `GAR_HTTP`, which bench.mjs sets. */
export const http = () => process.env.GAR_HTTP ?? 'fsspec';

/** DuckDB in a child process, as `@kanzo-tech/graphar`'s `Engine`. */
export class Engine {
  #child;
  #pending = [];
  constructor() {
    this.#child = spawn(python, [`${here}gar_engine.py`, '--http', http()], { stdio: ['pipe', 'pipe', 'inherit'] });
    createInterface({ input: this.#child.stdout }).on('line', (line) => {
      const { resolve, reject } = this.#pending.shift();
      const answer = JSON.parse(line);
      if (answer.ok) resolve(answer);
      else reject(new Error(answer.error));
    });
  }
  #ask(message) {
    return new Promise((resolve, reject) => {
      this.#pending.push({ resolve, reject });
      this.#child.stdin.write(`${JSON.stringify(message)}\n`);
    });
  }
  async query(sql) {
    const { rows, columns } = await this.#ask({ op: 'query', sql });
    return { numRows: rows, getChild: (name) => (name in columns ? { get: (i) => columns[name][i] } : null) };
  }
  /** Runs `sql` streaming: its rows, and the milliseconds to the first and to the last. */
  count(sql) {
    return this.#ask({ op: 'count', sql });
  }
  /** A new database: nothing of an earlier query is cached. */
  reset() {
    return this.#ask({ op: 'reset' });
  }
  version() {
    return this.#ask({ op: 'version' });
  }
  close() {
    this.#child.stdin.end();
  }
  kill() {
    this.#child.kill('SIGKILL');
  }
  /** The DuckDB process, whose CPU time is the client's. */
  get pid() {
    return this.#child.pid;
  }
}

/**
 * The graph at `base` (`http://host:port/dir`), attached to `engine` as the catalog `g`, read as
 * RDF: its mapping and shapes read, the triple patterns' SQL ready to ask.
 */
export async function open(engine, base) {
  // fsspec reads `web://` URLs (./gar_engine.py); httpfs reads them as they are.
  const web = http() === 'fsspec' ? base.replace(/^http:\/\//, 'web://') : base;
  const graph = await attach(engine, 'g', (paths) => paths.map((p) => `${web}/${p}`), { entry: 'lubm.graph.yml' });
  const view = await rdf(graph);
  if (view === null) throw new Error(`${base}/lubm.graph.yml names no mapping`);
  return view;
}

const { namedNode, literal } = DataFactory;

/** A term of the workload (`?x`, `<iri>`, or a literal `{ value, datatype }`) as RDF/JS, or none. */
function term(t) {
  if (typeof t === 'string' && t.startsWith('?')) return undefined;
  if (typeof t === 'string') return namedNode(t);
  return literal(t.value, t.datatype ? namedNode(t.datatype) : undefined);
}

/**
 * A query of the workload as SQL over the attached graph: each triple pattern the reader's own
 * query for it, joined on the variables they share; a filter on a variable's lexical form.
 * One row per solution, as SPARQL's `SELECT *` without `DISTINCT` counts them.
 */
export function sql(view, query) {
  const from = [];
  const where = [];
  const bound = new Map();
  query.patterns.forEach(([s, p, o], i) => {
    const t = `t${i}`;
    const { sql: q } = view.match({ subject: term(s), predicate: term(p), object: term(o) });
    from.push(`(${q}) AS ${t}`);
    // Each position: its value, and what makes it a term (kind, datatype, language).
    const iri = { kind: "'IRI'", datatype: 'NULL', language: 'NULL' };
    const positions = [
      [s, `${t}.subject`, iri],
      [p, `${t}.predicate`, iri],
      [o, `${t}.object`, { kind: `${t}.term_type`, datatype: `${t}.datatype`, language: `${t}.language` }],
    ];
    for (const [v, column, of] of positions) {
      if (typeof v !== 'string' || !v.startsWith('?')) continue;
      const seen = bound.get(v);
      if (!seen) {
        bound.set(v, { column, ...of });
        continue;
      }
      // The same term: the same value, kind, datatype and language.
      where.push(`${seen.column} = ${column}`);
      for (const k of ['kind', 'datatype', 'language']) {
        if (seen[k] !== of[k]) where.push(`${seen[k]} IS NOT DISTINCT FROM ${of[k]}`);
      }
    }
  });
  for (const f of query.filters ?? []) {
    const { column } = bound.get(f.variable);
    where.push(`${column} BETWEEN '${f.low}' AND '${f.high}'`);
  }
  const columns = [...bound.entries()].map(([v, { column }]) => `${column} AS "${v.slice(1)}"`);
  return `SELECT ${columns.join(', ')} FROM ${from.join(', ')}${where.length ? ` WHERE ${where.join(' AND ')}` : ''}`;
}
