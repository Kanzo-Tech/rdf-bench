// The TPF client: Comunica's SPARQL engine, with the TPF server's entry fragment as its one source.
import { QueryEngine } from '@comunica/query-sparql';

export { QueryEngine };

const XSD = 'http://www.w3.org/2001/XMLSchema#';

function term(t) {
  if (typeof t === 'string') return t.startsWith('?') ? t : `<${t}>`;
  return `${JSON.stringify(t.value)}${t.datatype ? `^^<${t.datatype}>` : ''}`;
}

/** A query of the workload as SPARQL: `SELECT *` over its patterns, and its filters. */
export function sparql(query) {
  const patterns = query.patterns.map((p) => `  ${p.map(term).join(' ')} .`);
  const filters = (query.filters ?? []).map(
    (f) =>
      `  FILTER(${f.variable} >= "${f.low}"^^<${XSD}${f.datatype}> && ${f.variable} <= "${f.high}"^^<${XSD}${f.datatype}>)`,
  );
  return `SELECT * WHERE {\n${[...patterns, ...filters].join('\n')}\n}`;
}

/** Runs `query` on `engine` over `source`: its rows, and the milliseconds to the first and last. */
export async function count(engine, source, text) {
  const start = performance.now();
  const stream = await engine.queryBindings(text, { sources: [source], lenient: false });
  let rows = 0;
  let first = null;
  await new Promise((resolve, reject) => {
    stream.on('data', () => {
      if (first === null) first = performance.now();
      rows += 1;
    });
    stream.on('end', resolve);
    stream.on('error', reject);
  });
  const end = performance.now();
  return { rows, first_ms: first === null ? null : first - start, total_ms: end - start };
}
