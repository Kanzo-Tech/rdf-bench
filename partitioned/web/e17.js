// E17 coordinator: ARGS = {workers, budget_mb, discard?, p: {n, m, vertex_chunk, edge_chunk, lz4, k?, iri, delta_keys}, gen?}
const W = ARGS.workers, p = { ...ARGS.p };
const root = await navigator.storage.getDirectory();
for await (const [name] of root.entries()) await root.removeEntry(name, { recursive: true });
const spillDir = await root.getDirectoryHandle("spill", { create: true });
// K from the budget: a write task holds up to two runs of each kind, three copies each.
const key = 58, name = 12;
if (!p.k) p.k = Math.max(1, Math.ceil((6 * (p.n * (key + name + 8 + 16) + p.m * 16)) / (ARGS.budget_mb * 2 ** 20)));
const K = p.k;
const module = await WebAssembly.compileStreaming(fetch("/pkg/partitioned_bg.wasm"));
const workers = await Promise.all([...Array(W)].map(() => new Promise((resolve) => {
  const w = new Worker("/worker.js", { type: "module" });
  w.onmessage = () => resolve(w); w.postMessage({ module });
})));
let seq = 0; const pending = new Map(); const wasmPeak = new Array(W).fill(0);
workers.forEach((w, i) => (w.onmessage = ({ data }) => {
  const r = pending.get(data.id); pending.delete(data.id);
  if (data.error) r.reject(new Error(data.error)); else { wasmPeak[i] = Math.max(wasmPeak[i], data.wasm_mb); r.resolve(data); }
}));
const send = (w, msg) => new Promise((resolve, reject) => { const id = ++seq; pending.set(id, { resolve, reject }); workers[w].postMessage({ ...msg, id }); });
const phases = {}; let opfsPeak = 0; const T0 = performance.now();
async function stage(name, msgs) {
  const t = performance.now(); const results = new Array(msgs.length); let next = 0;
  await Promise.all(workers.map(async (_, w) => { while (next < msgs.length) { const i = next++; results[i] = await send(w, msgs[i]); } }));
  phases[name] = +((performance.now() - t) / 1000).toFixed(2);
  const { usage } = await navigator.storage.estimate(); opfsPeak = Math.max(opfsPeak, usage);
  console.log(`[${((performance.now() - T0) / 1000).toFixed(1)}s] ${name} ${phases[name]}s`);
  return results.map((r) => r.res);
}
const range = (n) => [...Array(n).keys()];
const res = { workers: W, k: K, p };
try {
  if (ARGS.gen) { await stage("generate_only", range(W).map((w) => ({ task: { p, stage: "gen", w, workers: W } }))); }
  p.iri = !!p.iri; p.delta_keys = !!p.delta_keys; p.bounds = [];
  if (p.iri) p.bounds = (await stage("s0_bounds", [{ task: { p, stage: "s0" } }]))[0].bounds;
  const s1 = await stage("s1_vertices_scatter", range(W).map((w) => ({ task: { p, stage: "s1", w, workers: W }, slots: range(K).map((b) => `v_${w}_${b}`) })));
  const counts = range(K).map((b) => s1.reduce((a, r) => a + r.counts[b], 0));
  const offsets = []; let n = 0; for (const c of counts) { offsets.push(n); n += c; }
  await stage("s2_vertices_sort", range(K).map((b) => ({ task: { p, stage: "s2", offset: offsets[b] }, groups: [range(W).map((w) => `v_${w}_${b}`)], slots: [`vs_${b}`, `m_${b}`], consume: range(W).map((w) => `v_${w}_${b}`) })));
  // The vertex chunks as soon as they are numbered, so the sorted runs do not outlive S2.
  const span = Math.max(1, Math.round(n / K / p.vertex_chunk)) * p.vertex_chunk;
  const ranges = []; for (let v0 = 0; v0 < n; v0 += span) ranges.push([v0, Math.min(v0 + span, n)]);
  const overlapping = ([v0, v1]) => range(K).filter((b) => counts[b] && offsets[b] < v1 && offsets[b] + counts[b] > v0);
  const sv = await stage("s2b_write_vertices", ranges.map(([v0, v1]) => { const parts = overlapping([v0, v1]); return { task: { p, stage: "s6", side: "vertices", v0, v1, n, firsts: parts.map((b) => offsets[b]) }, groups: [parts.map((b) => `vs_${b}`), []], discard: ARGS.discard }; }));
  for (const b of range(K)) { try { await spillDir.removeEntry(`vs_${b}`); } catch {} }
  const s3 = await stage("s3_edges_scatter_by_dst", range(W).map((w) => ({ task: { p, stage: "s3", w, workers: W }, slots: range(K).map((b) => `ed_${w}_${b}`) })));
  const s4 = await stage("s4_dst_to_id_scatter_by_src", range(K).map((b) => ({ task: { p, stage: "s4" }, groups: [[`m_${b}`], range(W).map((w) => `ed_${w}_${b}`)], slots: range(K).map((c) => `es_${b}_${c}`), consume: range(W).map((w) => `ed_${w}_${b}`) })));
  const s5 = await stage("s5_src_to_id_sort", range(K).map((b) => ({ task: { p, stage: "s5" }, groups: [[`m_${b}`], range(K).map((c) => `es_${c}_${b}`)], slots: [`er_${b}`], consume: [`m_${b}`, ...range(K).map((c) => `es_${c}_${b}`)] })));
  const s6 = await stage("s6_write_edges", ranges.map(([v0, v1]) => { const parts = overlapping([v0, v1]); return { task: { p, stage: "s6", side: "edges", v0, v1, n, firsts: [] }, groups: [[], parts.map((b) => `er_${b}`)], discard: ARGS.discard }; }));
  for (const b of range(K)) { try { await spillDir.removeEntry(`er_${b}`); } catch {} }
  const s7 = await stage("s7_commit", [{ task: { p, stage: "s7", n }, discard: ARGS.discard }]);
  const sum = (rs, f) => rs.reduce((a, r) => a + (r[f] ?? 0), 0);
  Object.assign(res, {
    ok: true, plan: p.iri ? "E17" : "E16", seconds: +((performance.now() - T0) / 1000).toFixed(2), phases,
    vertices: sum(sv, "vertices"), edges: sum(s6, "edges"), dropped: sum(s4, "dropped") + sum(s5, "dropped"),
    print: s5.reduce((a, r) => (a + BigInt(r.print)) % 2n ** 64n, 0n).toString(16),
    spilled_mb: Math.round((sum(s1, "spilled") + sum(s3, "spilled") + sum(s4, "spilled") + sum(s5, "spilled")) / 2 ** 20),
    written_mb: Math.round((sum(sv, "written") + sum(s6, "written") + sum(s7, "written")) / 2 ** 20), graph_discarded: !!ARGS.discard, tasks_write: s6.length,
  });
} catch (e) { Object.assign(res, { ok: false, error: String(e.message ?? e), phases, seconds: +((performance.now() - T0) / 1000).toFixed(2) }); }
res.opfs_peak_mb = Math.round(opfsPeak / 2 ** 20); res.wasm_mb_per_worker = wasmPeak.map(Math.round);
res.quota_gb = +((await navigator.storage.estimate()).quota / 2 ** 30).toFixed(1);
workers.forEach((w) => w.terminate());
console.log("RESULT " + JSON.stringify(res));
return res;
