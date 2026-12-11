// The tpf suite: one graph served two ways on this host, and read by two clients through one
// counting proxy (./proxy.mjs), into `results/tpf.json`:
//
//   node src/bench.mjs [--workload lubm-uba|lubm] [--scales 1,10,60] [--runs 3] [--runs-latency 1] [--latencies 0,20] [--clients 1,2,4,8]
//                      [--timeout 900] [--http fsspec|httpfs] [--kind access|bgp] [--work DIR] [--out ../../results/tpf.json]
//
// - TPF: the Linked Data Fragments server (`@ldf/server`, ../server) over the graph's HDT file,
//   pages of 100, read by Comunica (`@comunica/query-sparql`), which runs SPARQL over TPF.
// - GAR: the same graph as Apache GraphAr (./write-gar.mjs), served by a static file server that
//   answers GET, HEAD and byte ranges and nothing else (./static.mjs), read by `@kanzo-tech/graphar`
//   over DuckDB in the client (./gar.mjs, ./gar_engine.py).
//
// Every query of ./workload.mjs is asked by both, `--runs` times each (`--runs-latency` times under
// an added latency), every run cold: a new
// Comunica engine, or a new DuckDB that attaches the graph before it queries. And once more as one
// session per client, the graph attached (or the engine built) once for the whole workload. For each:
// rows (both must agree, or the run fails), requests and bytes as the proxy counted them, time to the
// first and the last row, and the CPU time the server's processes spent. With `--latencies`, the
// proxy holds every request that long first. With `--clients`, that many client processes run the
// whole workload at once, per approach: wall time and the server's CPU.
//
// Each scale's files are made once and kept under the work directory: the N-Triples and shapes by
// the workload's generator (`workloads/lubm`, or `workloads/lubm-uba` with its shape map), HDT by
// hdt-java's rdf2hdt (../hdt), GAR by ./write-gar.mjs (`lubm`) or by ../gar-writer, graphar-rdf at
// the package's rev typing each subject by the shape map (`lubm-uba`, whose shapes fix no class).
import { execFileSync, spawn } from 'node:child_process';
import { closeSync, existsSync, openSync, readFileSync, readSync, readdirSync, statSync, writeFileSync } from 'node:fs';
import { cpus, totalmem } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';
import { Engine, open, sql } from './gar.mjs';
import { QueryEngine, count, sparql } from './tpf.mjs';
import { queries as workloadQueries } from './workload.mjs';

const here = (p) => fileURLToPath(new URL(p, import.meta.url));
const TPF_SERVER = 18100;
const STATIC_SERVER = 18101;
const TPF_PROXY = 18200;
const GAR_PROXY = 18201;
const CONTROL = 18299;

// httpfs opens a connection per request, and on macOS each one it closes holds its port in
// TIME_WAIT for 30 s, out of 16,384: eight clients can run out of ports. Before each concurrent
// phase, wait (not timed) until fewer than 2,000 are held.
async function drainTimeWait() {
  if (process.platform !== 'darwin') return;
  for (let i = 0; i < 60; i++) {
    const held = sh('sh', ['-c', 'netstat -an -p tcp | grep -c TIME_WAIT || true']);
    if (Number(held) < 2000) return;
    await new Promise((r) => setTimeout(r, 1000));
  }
}

function args() {
  const a = {
    workload: 'lubm-uba',
    scales: [1, 10, 60],
    runs: 3,
    runsLatency: 1,
    latencies: [0, 20],
    clients: [1, 2, 4, 8],
    timeout: 900,
    http: 'fsspec',
    kind: null,
    work: '/tmp/rdf-bench-tpf',
    out: here('../../../results/tpf.json'),
  };
  const argv = process.argv.slice(2);
  for (let i = 0; i < argv.length; i += 2) {
    const [flag, value] = [argv[i], argv[i + 1]];
    const list = () => value.split(',').filter(Boolean).map(Number);
    if (flag === '--workload') a.workload = value;
    else if (flag === '--scales') a.scales = list();
    else if (flag === '--runs') a.runs = Number(value);
    else if (flag === '--runs-latency') a.runsLatency = Number(value);
    else if (flag === '--latencies') a.latencies = list();
    else if (flag === '--clients') a.clients = list();
    else if (flag === '--timeout') a.timeout = Number(value);
    else if (flag === '--http') a.http = value;
    else if (flag === '--kind') a.kind = value;
    else if (flag === '--work') a.work = value;
    else if (flag === '--out') a.out = value;
    else throw new Error(`unknown flag ${flag}`);
  }
  if (!['fsspec', 'httpfs'].includes(a.http)) throw new Error(`--http ${a.http}: fsspec or httpfs`);
  // How the GAR client's DuckDB reads HTTP (./gar.mjs), in this process and every client process.
  process.env.GAR_HTTP = a.http;
  // Which queries the client processes ask (./client.mjs), as this process does.
  if (a.kind !== null) process.env.BENCH_KIND = a.kind;
  return a;
}

const log = (...m) => console.error(new Date().toISOString().slice(11, 19), ...m);
const run = (cmd, argv, opts = {}) => execFileSync(cmd, argv, { stdio: ['ignore', 'pipe', 'inherit'], ...opts }).toString();
const sh = (cmd, argv) => {
  try {
    return execFileSync(cmd, argv, { stdio: ['ignore', 'pipe', 'ignore'] }).toString().trim();
  } catch {
    return '';
  }
};
const median = (xs) => {
  const s = [...xs].sort((x, y) => x - y);
  return s.length ? s[Math.floor(s.length / 2)] : null;
};
const size = (path) =>
  statSync(path).isDirectory() ? readdirSync(path).reduce((n, f) => n + size(join(path, f)), 0) : statSync(path).size;
const files = (path) =>
  statSync(path).isDirectory() ? readdirSync(path).reduce((n, f) => n + files(join(path, f)), 0) : 1;

// --- The files of a scale -------------------------------------------------------------------

function prepare(work, workload, scale) {
  const dir = join(work, `${workload}-${scale}`);
  const made = {};
  if (!existsSync(join(dir, 'data.nt'))) {
    log(`scale ${scale}: generating ${workload}`);
    run('cargo', ['run', '--release', '-q', '--manifest-path', here(`../../../workloads/${workload}/Cargo.toml`), '--', String(scale), dir]);
  }
  const hdt = join(dir, 'data.hdt');
  if (!existsSync(hdt)) {
    log(`scale ${scale}: HDT`);
    const t = performance.now();
    run('java', ['-cp', `${here('../../hdt/target/lib')}/*`, 'org.rdfhdt.hdt.tools.RDF2HDT', '-rdftype', 'ntriples', join(dir, 'data.nt'), hdt]);
    made.hdt_seconds = (performance.now() - t) / 1000;
  }
  if (!existsSync(join(dir, 'gar', 'lubm.graph.yml'))) {
    log(`scale ${scale}: GAR`);
    const out =
      workload === 'lubm-uba'
        ? run('cargo', ['run', '--release', '-q', '--manifest-path', here('../../gar-writer/Cargo.toml'), '--', dir])
        : run('node', ['--max-old-space-size=8192', here('./write-gar.mjs'), dir]);
    made.gar_seconds = JSON.parse(out).seconds;
  }
  return { dir, made };
}

// --- Servers, the proxy, and the CPU time of a process tree ---------------------------------

function start(cmd, argv, logFile) {
  const child = spawn(cmd, argv, { stdio: ['ignore', 'pipe', 'pipe'] });
  const chunks = [];
  child.stdout.on('data', (c) => chunks.push(c));
  child.stderr.on('data', (c) => chunks.push(c));
  child.on('exit', () => writeFileSync(logFile, Buffer.concat(chunks)));
  return child;
}

async function ready(url, ms = 120_000) {
  const until = Date.now() + ms;
  while (Date.now() < until) {
    try {
      await fetch(url);
      return;
    } catch {
      await new Promise((r) => setTimeout(r, 250));
    }
  }
  throw new Error(`${url} did not answer`);
}

/** Every process under `root`, `root` among them. */
function procChildren() {
  const children = new Map();
  for (const p of readdirSync('/proc')) {
    if (!/^\d+$/.test(p)) continue;
    try {
      const stat = readFileSync(`/proc/${p}/stat`, 'utf8');
      const ppid = Number(stat.slice(stat.lastIndexOf(')') + 2).split(' ')[1]);
      if (!children.has(ppid)) children.set(ppid, []);
      children.get(ppid).push(Number(p));
    } catch {}
  }
  return children;
}

function tree(root, children = procChildren()) {
  const out = [];
  const stack = [root];
  while (stack.length) {
    const p = stack.pop();
    out.push(p);
    stack.push(...(children.get(p) ?? []));
  }
  return out;
}

/**
 * The CPU time every thread of every process under `root` has run, in ms: on Linux from `schedstat`
 * (ns); elsewhere (macOS) from `ps`'s accumulated user and system time of each process, to 10 ms.
 */
function cpuMs(root) {
  if (process.platform !== 'linux') return psCpuMs(root);
  let ns = 0;
  for (const p of tree(root)) {
    try {
      for (const t of readdirSync(`/proc/${p}/task`)) {
        ns += Number(readFileSync(`/proc/${p}/task/${t}/schedstat`, 'utf8').split(' ')[0]);
      }
    } catch {}
  }
  return ns / 1e6;
}

const CPU_SOURCE =
  process.platform === 'linux' ? '/proc/*/task/*/schedstat (ns)' : "ps -o time (each process's user + system time, 10 ms)";

function psCpuMs(root) {
  const children = new Map();
  const time = new Map();
  for (const line of sh('ps', ['-A', '-o', 'pid=,ppid=,time=']).split('\n')) {
    const [pid, ppid, t] = line.trim().split(/\s+/);
    if (!t) continue;
    if (!children.has(Number(ppid))) children.set(Number(ppid), []);
    children.get(Number(ppid)).push(Number(pid));
    // [[dd-]hh:]mm:ss.ss
    const [d, rest] = t.includes('-') ? t.split('-') : ['0', t];
    const ms = rest.split(':').reduce((n, x) => n * 60 + Number(x), 0) * 1000 + Number(d) * 86_400_000;
    time.set(Number(pid), ms);
  }
  return tree(root, children).reduce((n, p) => n + (time.get(p) ?? 0), 0);
}

const control = async (path) => (await fetch(`http://127.0.0.1:${CONTROL}/${path}`)).json();

// --- One measurement ------------------------------------------------------------------------

function withTimeout(promise, seconds, onTimeout) {
  let timer;
  return Promise.race([
    promise.finally(() => clearTimeout(timer)),
    new Promise((_, reject) => {
      timer = setTimeout(() => {
        onTimeout?.();
        reject(new Error(`timeout after ${seconds} s`));
      }, seconds * 1000);
    }),
  ]);
}

/**
 * Measures `body`: the proxy's counts for `side`, the server's CPU, this process's CPU (and the
 * DuckDB child's, for GAR), wall time. `body` answers what it measured itself.
 */
async function measured(side, server, clientChild, body) {
  await control('reset');
  const s0 = cpuMs(server);
  const c0 = process.cpuUsage();
  const k0 = clientChild ? cpuMs(clientChild) : 0;
  const t0 = performance.now();
  const answer = await body();
  const wall = performance.now() - t0;
  const c1 = process.cpuUsage(c0);
  const k1 = clientChild ? cpuMs(clientChild) : 0;
  const stats = (await control('stats'))[side];
  return {
    ...answer,
    wall_ms: wall,
    requests: stats.requests,
    retries: stats.retries,
    bytes: stats.bytes,
    body_bytes: stats.body_bytes,
    request_bytes: stats.request_bytes,
    http_errors: stats.http_errors,
    server_cpu_ms: cpuMs(server) - s0,
    client_cpu_ms: (c1.user + c1.system) / 1000 + (k1 - k0),
  };
}

/** The run whose total time is the median, with every run's times beside it. */
function summary(runs) {
  const ok = runs.filter((r) => !r.error);
  if (!ok.length) return { error: runs[0]?.error ?? 'no run' };
  const mid = median(ok.map((r) => r.total_ms));
  const pick = ok.find((r) => r.total_ms === mid);
  return {
    ...pick,
    runs_total_ms: ok.map((r) => r.total_ms),
    runs_requests: ok.map((r) => r.requests),
    first_ms: median(ok.map((r) => r.first_ms)),
    server_cpu_ms: median(ok.map((r) => r.server_cpu_ms)),
    client_cpu_ms: median(ok.map((r) => r.client_cpu_ms)),
    ...(ok.length < runs.length ? { failed_runs: runs.filter((r) => r.error).map((r) => r.error) } : {}),
  };
}

// --- The two approaches, cold and as a session -----------------------------------------------

async function tpfCold(q, servers, a) {
  const engine = new QueryEngine();
  try {
    return await measured('tpf', servers.tpf.pid, null, () =>
      withTimeout(count(engine, servers.tpfUrl, sparql(q)), a.timeout),
    );
  } catch (e) {
    return { error: e.message };
  }
}

let gar = null;
const garEngine = () => (gar ??= new Engine());

async function garCold(q, servers, a) {
  const engine = garEngine();
  await engine.reset();
  try {
    return await measured('gar', servers.static.pid, engine.pid, () =>
      withTimeout(
        (async () => {
          const t0 = performance.now();
          const graph = await open(engine, servers.garUrl);
          const attachMs = performance.now() - t0;
          const attach = (await control('stats')).gar;
          const r = await engine.count(sql(graph, q));
          const total = performance.now() - t0;
          return {
            rows: r.rows,
            first_ms: r.first_ms === null ? null : attachMs + r.first_ms,
            total_ms: total,
            attach: { ms: attachMs, requests: attach.requests, bytes: attach.bytes },
            query_ms: r.total_ms,
          };
        })(),
        a.timeout,
        () => {
          engine.kill();
          gar = null;
        },
      ),
    );
  } catch (e) {
    return { error: e.message };
  }
}

/** The whole workload as one session per approach: what each query costs once set up. */
async function sessions(servers, a) {
  const out = { tpf: {}, gar: {} };
  const engine = new QueryEngine();
  for (const q of QUERIES) {
    try {
      out.tpf[q.name] = await measured('tpf', servers.tpf.pid, null, () =>
        withTimeout(count(engine, servers.tpfUrl, sparql(q)), a.timeout),
      );
    } catch (e) {
      out.tpf[q.name] = { error: e.message };
    }
  }
  const g = garEngine();
  await g.reset();
  const t0 = performance.now();
  let graph;
  out.gar_attach = await measured('gar', servers.static.pid, g.pid, async () => {
    graph = await open(g, servers.garUrl);
    return { total_ms: performance.now() - t0 };
  });
  for (const q of QUERIES) {
    try {
      out.gar[q.name] = await measured('gar', servers.static.pid, g.pid, () =>
        withTimeout(g.count(sql(graph, q)), a.timeout, () => {
          g.kill();
          gar = null;
        }),
      );
    } catch (e) {
      out.gar[q.name] = { error: e.message };
    }
  }
  return out;
}

/** The resident memory of every process under `root`, in bytes (`VmRSS` of `/proc/<pid>/status`); null off Linux. */
function rssBytes(root) {
  let pids;
  try {
    pids = tree(root);
  } catch {
    return null;
  }
  let kb = 0;
  let any = false;
  for (const p of pids) {
    try {
      const m = /^VmRSS:\s+(\d+) kB/m.exec(readFileSync(`/proc/${p}/status`, 'utf8'));
      if (m) {
        kb += Number(m[1]);
        any = true;
      }
    } catch {}
  }
  return any ? kb * 1024 : null;
}

/**
 * One client process of the concurrency runs, watched: its lines on stdout, the tail of its stderr
 * (also passed on to ours), how it exited, and the peak resident memory of its process tree, sampled
 * every 200 ms. What a client that answered nothing died of is then said from these, never parsed out
 * of a line it did not write.
 */
function client(approach, base, workload) {
  const child = spawn('node', [here('./client.mjs'), approach, base, workload, '--http', process.env.GAR_HTTP], {
    stdio: ['pipe', 'pipe', 'pipe'],
  });
  const c = { child, lines: createInterface({ input: child.stdout })[Symbol.asyncIterator](), stderr: '', peak: null, killed: null };
  child.stderr.on('data', (chunk) => {
    process.stderr.write(chunk);
    c.stderr = (c.stderr + chunk.toString()).slice(-2000);
  });
  c.exited = new Promise((resolve) => child.on('exit', (code, signal) => resolve({ code, signal })));
  const sample = () => {
    const rss = rssBytes(child.pid);
    if (rss !== null && rss > (c.peak ?? 0)) c.peak = rss;
  };
  const timer = setInterval(sample, 200);
  c.exited.then(() => clearInterval(timer));
  return c;
}

/**
 * The client's next line, as JSON. A client that ends its output without one has exited: the answer
 * is then why, from its exit status, the harness's own kill (`killed`), its peak memory and the last
 * of its stderr. A signal the harness did not send is the system's: SIGKILL is what the kernel's
 * OOM killer (Linux) or jetsam (macOS) sends, and the peak memory says how large it had grown.
 */
async function answer(c) {
  const { value, done } = await c.lines.next();
  if (!done) {
    try {
      return JSON.parse(value);
    } catch {
      return { error: `the client wrote ${JSON.stringify(value.slice(0, 200))}, not JSON` };
    }
  }
  const { code, signal } = await c.exited;
  const peak = c.peak === null ? null : Math.round(c.peak / 2 ** 20);
  const how =
    c.killed ??
    (signal
      ? `killed by ${signal}, which the harness did not send${signal === 'SIGKILL' ? " (what the kernel's out-of-memory killer sends)" : ''}`
      : `exited with code ${code} without an answer`);
  const tail = c.stderr.trim().split('\n').slice(-3).join(' | ');
  return {
    error: `${how}${peak === null ? '' : `, peak resident ${peak} MiB`}${tail ? `; stderr: ${tail}` : ''}`,
    exit: { code, signal },
    peak_rss_bytes: c.peak,
  };
}

/**
 * `n` client processes running the workload at once against one approach. A client that fails is
 * recorded with its cause (`clients`, and `error` naming each); the figures of the run are kept, and
 * the proxy's count of every response that was not a success (`http_errors`, by status) says what
 * the server answered.
 */
async function concurrent(approach, n, servers, a) {
  const base = approach === 'tpf' ? servers.tpfUrl : servers.garUrl;
  const children = Array.from({ length: n }, () => client(approach, base, a.workload));
  const killAll = (why) =>
    children.forEach((c) => {
      c.killed ??= why;
      c.child.kill('SIGKILL');
    });
  try {
    for (const c of children) {
      const { value, done } = await c.lines.next();
      if (done || value !== 'ready') {
        const why = done ? (await answer(c)).error : `said ${value}`;
        throw new Error(`a client did not get ready: ${why}`);
      }
    }
  } catch (e) {
    killAll('killed by the harness: another client did not get ready');
    return { error: e.message };
  }
  const server = approach === 'tpf' ? servers.tpf.pid : servers.static.pid;
  try {
    const r = await measured(approach, server, null, () =>
      withTimeout(
        (async () => {
          const t0 = performance.now();
          for (const c of children) c.child.stdin.write('go\n');
          const results = await Promise.all(children.map(answer));
          return { total_ms: performance.now() - t0, results };
        })(),
        a.timeout * QUERIES.length,
        () => killAll(`killed by the harness after ${a.timeout * QUERIES.length} s, the run's timeout`),
      ),
    );
    const { results, ...rest } = r;
    const failed = results.map((x, i) => [i, x]).filter(([, x]) => x.error);
    const clients = results.map((x) =>
      x.error ? { error: x.error, exit: x.exit ?? null, peak_rss_bytes: x.peak_rss_bytes ?? null } : { ms: x.ms },
    );
    const out = {
      ...rest,
      client_ms: results.filter((x) => !x.error).map((x) => x.ms),
      rows: results.filter((x) => !x.error).map((x) => x.rows),
      clients,
    };
    if (failed.length) {
      out.error = `${failed.length} of ${n} clients failed: ${failed.map(([i, x]) => `client ${i}: ${x.error}`).join('; ')}`;
    }
    return out;
  } catch (e) {
    killAll('killed by the harness after the run failed');
    const clients = await Promise.all(children.map(answer));
    return { error: e.message, clients: clients.map(({ error, exit, peak_rss_bytes }) => ({ error, exit, peak_rss_bytes })) };
  } finally {
    // No client outlives its run, whatever became of it.
    for (const c of children) if (c.child.exitCode === null && c.child.signalCode === null) c.child.kill('SIGKILL');
  }
}

/** The lines of an N-Triples file, counted in bytes: at 60 universities it is past V8's longest string. */
function lines(path) {
  const fd = openSync(path, 'r');
  const buf = Buffer.alloc(1 << 24);
  let n = 0;
  for (let k; (k = readSync(fd, buf, 0, buf.length, null)) > 0; ) {
    for (let i = buf.indexOf(10, 0); i !== -1 && i < k; i = buf.indexOf(10, i + 1)) n++;
  }
  closeSync(fd);
  return n;
}

// --- A scale --------------------------------------------------------------------------------

async function scale(a, s) {
  const { dir, made } = prepare(a.work, a.workload, s);
  const triples = lines(join(dir, 'data.nt'));
  const config = join(dir, 'ldf.json');
  writeFileSync(
    config,
    JSON.stringify(
      {
        '@context': 'https://linkedsoftwaredependencies.org/bundles/npm/@ldf/server/^3.0.0/components/context.jsonld',
        '@id': 'urn:ldf-server:my',
        import: 'preset-qpf:config-defaults.json',
        title: 'LUBM',
        baseURL: `http://127.0.0.1:${TPF_PROXY}/`,
        port: TPF_SERVER,
        workers: 1,
        datasources: [
          {
            '@id': 'urn:ldf-server:lubm',
            '@type': 'HdtDatasource',
            datasourceTitle: 'LUBM',
            datasourcePath: 'lubm',
            hdtFile: join(dir, 'data.hdt'),
          },
        ],
      },
      null,
      2,
    ),
  );
  log(`scale ${s}: ${triples} triples; starting the servers`);
  const servers = {
    tpf: start('node', [here('../../server/node_modules/@ldf/server/bin/ldf-server'), config], join(dir, 'ldf.log')),
    static: start('node', [here('./static.mjs'), dir, String(STATIC_SERVER)], join(dir, 'static.log')),
    proxy: start(
      'node',
      [here('./proxy.mjs'), String(CONTROL), `tpf=${TPF_PROXY}:${TPF_SERVER}`, `gar=${GAR_PROXY}:${STATIC_SERVER}`],
      join(dir, 'proxy.log'),
    ),
    tpfUrl: `http://127.0.0.1:${TPF_PROXY}/lubm`,
    garUrl: `http://127.0.0.1:${GAR_PROXY}/gar`,
  };
  try {
    await ready(`http://127.0.0.1:${CONTROL}/stats`);
    await ready(`http://127.0.0.1:${TPF_SERVER}/lubm`);
    await ready(`http://127.0.0.1:${STATIC_SERVER}/gar/lubm.graph.yml`);
    // The HDT index (`data.hdt.index.v1-1`) is made when the server first opens the file.
    const index = readdirSync(dir).find((f) => f.startsWith('data.hdt.index'));

    const byLatency = {};
    for (const latency of a.latencies) {
      await control(`latency?ms=${latency}`);
      log(`scale ${s}, latency ${latency} ms`);
      const cold = {};
      for (const q of QUERIES) {
        const tpfRuns = [];
        const garRuns = [];
        for (let r = 0; r < (latency === 0 ? a.runs : a.runsLatency); r++) {
          tpfRuns.push(await tpfCold(q, servers, a));
          garRuns.push(await garCold(q, servers, a));
        }
        const tpf = summary(tpfRuns);
        const garS = summary(garRuns);
        const counts = [...tpfRuns, ...garRuns].filter((r) => !r.error).map((r) => r.rows);
        if (new Set(counts).size > 1) throw new Error(`${q.name} at scale ${s}: the counts differ, ${counts}`);
        cold[q.name] = { rows: counts[0] ?? null, tpf, gar: garS };
        log(
          `  ${q.name}: ${counts[0]} rows; TPF ${tpf.requests} req ${tpf.bytes} B ${tpf.total_ms?.toFixed(0)} ms; ` +
            `GAR ${garS.requests} req ${garS.bytes} B ${garS.total_ms?.toFixed(0)} ms`,
        );
      }
      log(`scale ${s}, latency ${latency} ms: sessions`);
      const session = await sessions(servers, a);
      for (const q of QUERIES) {
        for (const side of ['tpf', 'gar']) {
          const r = session[side][q.name];
          if (!r.error && cold[q.name].rows !== null && r.rows !== cold[q.name].rows)
            throw new Error(`${q.name} at scale ${s}: ${side}'s session counted ${r.rows}`);
        }
      }
      byLatency[latency] = { cold, session };
    }

    await control('latency?ms=0');
    const concurrency = {};
    for (const n of a.clients) {
      for (const approach of ['tpf', 'gar']) {
        await drainTimeWait();
        log(`scale ${s}: ${n} ${approach} clients at once`);
        const r = await concurrent(approach, n, servers, a);
        // Every client that answered must have counted what the cold runs counted.
        for (const rows of r.rows ?? []) {
          for (const q of QUERIES) {
            const want = byLatency[a.latencies[0]].cold[q.name].rows;
            if (want !== null && rows[q.name] !== want) throw new Error(`${q.name}: a ${approach} client counted ${rows[q.name]}`);
          }
        }
        delete r.rows;
        if (r.error) log(`  ${n} ${approach} clients: ${r.error}`);
        // The clients are other processes: this one's CPU is none of theirs.
        delete r.client_cpu_ms;
        (concurrency[n] ??= {})[approach] = r;
      }
    }
    return {
      workload: a.workload,
      scale: s,
      triples,
      size_bytes: {
        nt: size(join(dir, 'data.nt')),
        hdt: size(join(dir, 'data.hdt')),
        hdt_index: index ? size(join(dir, index)) : null,
        gar: size(join(dir, 'gar')),
        gar_files: files(join(dir, 'gar')),
      },
      write_seconds: { hdt: made.hdt_seconds ?? null, gar: made.gar_seconds ?? null },
      latency: byLatency,
      concurrency,
    };
  } finally {
    for (const k of ['tpf', 'static', 'proxy']) servers[k].kill();
    gar?.close();
    gar = null;
  }
}

// --- Where it ran, and the file -----------------------------------------------------------------

function versions() {
  const pkg = (p) => JSON.parse(readFileSync(here(p), 'utf8')).version;
  const engine = new Engine();
  return engine.version().then((v) => {
    engine.close();
    return {
      node: process.version,
      '@ldf/server': pkg('../../server/node_modules/@ldf/server/package.json'),
      '@ldf/datasource-hdt': pkg('../../server/node_modules/@ldf/datasource-hdt/package.json'),
      hdt: `${pkg('../../server/node_modules/hdt/package.json')} (Node bindings of hdt-cpp)`,
      'hdt-java': '3.0.10 (rdf2hdt)',
      java: sh('java', ['-version']) || sh('sh', ['-c', 'java -version 2>&1 | grep version']),
      '@comunica/query-sparql': pkg('../node_modules/@comunica/query-sparql/package.json'),
      '@kanzo-tech/graphar': pkg('../node_modules/@kanzo-tech/graphar/package.json'),
      'graphar-rdf':
        a.workload === 'lubm-uba'
          ? 'graphar v0.1.0-alpha.7 (e59f376), the rev inside @kanzo-tech/graphar, natively in ../gar-writer with the shape map of workloads/lubm-uba'
          : 'the wasm32 build inside @kanzo-tech/graphar (graphar v0.1.0-alpha.7, e59f376)',
      duckdb: `${v.duckdb} (Python)`,
      gar_http: v.http,
      ...(v.httpfs ? { httpfs: `${v.httpfs} (DuckDB extension, from extensions.duckdb.org)` } : { fsspec: v.fsspec }),
      python: sh(here('../.venv/bin/python'), ['--version']),
    };
  });
}

function host() {
  const memory = Math.round((totalmem() / 2 ** 30) * 10) / 10;
  return { cpu: cpus()[0]?.model, cores: cpus().length, memory_gib: memory, os: sh('uname', ['-sr']), cpu_time: CPU_SOURCE };
}

const a = args();
const QUERIES = workloadQueries(a.workload, process.env.BENCH_KIND);
const workloads = [];
for (const s of a.scales) workloads.push(await scale(a, s));
const repo = here('../../..');
const generatedBy = `node src/bench.mjs (in tpf/client/) ${process.argv
  .slice(2)
  .join(' ')
  .replace(/--(work|out) \S+ ?/g, '')}`.trim();
const results = {
  suite: 'tpf',
  workload: a.workload,
  generated_by: generatedBy,
  commit: sh('git', ['-C', repo, 'rev-parse', 'HEAD']),
  dirty: sh('git', ['-C', repo, 'status', '--porcelain', '--untracked-files=no']) !== '',
  date: new Date().toISOString().replace(/\.\d+Z$/, 'Z'),
  host: host(),
  runs: a.runs,
  runs_latency: a.runsLatency,
  kind: a.kind ?? 'all',
  gar_chunk_size: 65536,
  gar_compression: "SNAPPY, @kanzo-tech/graphar/write's only codec",
  timing:
    'cold: the median of `runs` runs (`runs_latency` under an added latency) by total time, each with a new client (a new Comunica engine; a new DuckDB that attaches the graph first); session: one run, one client for the whole workload; localhost, through the counting proxy',
  page_size: 100,
  timeout_seconds: a.timeout,
  versions: await versions(),
  queries: Object.fromEntries(QUERIES.map((q) => [q.name, sparql(q)])),
  workloads,
};
writeFileSync(a.out, `${JSON.stringify(results, null, 2)}\n`);
log(`wrote ${a.out}`);
process.exit(0);
