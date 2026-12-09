// One wasm instance per worker, sharing nothing: a task's inputs are read from OPFS, its spill
// written through sync access handles, its graph files written after it returns.
import init, { run_task } from "./pkg/partitioned.js";
let wasm, spill, out, inputs = [], handles = [], offsets = [], outputs = [];
globalThis.poc_inputs = (g) => inputs[g] ?? [];
globalThis.poc_append = (slot, bytes) => { handles[slot].write(bytes, { at: offsets[slot] }); offsets[slot] += bytes.length; };
globalThis.poc_output = (path, bytes) => { outputs.push([path, bytes.slice()]); };
const read = async (name) => {
  let fh; try { fh = await spill.getFileHandle(name); } catch { return null; }
  const file = await fh.getFile();
  return file.size ? new Uint8Array(await file.arrayBuffer()) : null;
};
const write = async (path, bytes) => {
  const parts = path.split("/"); let dir = out;
  for (const p of parts.slice(0, -1)) dir = await dir.getDirectoryHandle(p, { create: true });
  const h = await (await dir.getFileHandle(parts.at(-1), { create: true })).createSyncAccessHandle();
  h.truncate(0); h.write(bytes, { at: 0 }); h.flush(); h.close();
};
onmessage = async ({ data }) => {
  if (data.module) {
    wasm = await init({ module_or_path: data.module });
    const root = await navigator.storage.getDirectory();
    spill = await root.getDirectoryHandle("spill", { create: true });
    out = await root.getDirectoryHandle("out", { create: true });
    postMessage({ ready: true });
    return;
  }
  const { id, task, groups = [], slots = [], consume = [], discard } = data;
  const t0 = performance.now();
  try {
    inputs = [];
    for (const g of groups) { const files = []; for (const n of g) { const b = await read(n); if (b) files.push(b); } inputs.push(files); }
    handles = []; offsets = [];
    for (const s of slots) { handles.push(await (await spill.getFileHandle(s, { create: true })).createSyncAccessHandle()); offsets.push(0); }
    const t1 = performance.now();
    const res = JSON.parse(run_task(JSON.stringify(task)));
    const t2 = performance.now();
    for (const h of handles) { h.flush(); h.close(); }
    handles = []; inputs = [];
    // `discard`: the graph's bytes are counted and dropped — in Keasy they go to the cloud store,
    // not OPFS, and OPFS is kept for the spill.
    if (!discard) for (const [path, bytes] of outputs) await write(path, bytes);
    outputs = [];
    for (const n of consume) { try { await spill.removeEntry(n); } catch {} }
    postMessage({ id, res, wasm_s: (t2 - t1) / 1000, s: (performance.now() - t0) / 1000, wasm_mb: wasm.memory.buffer.byteLength / 2 ** 20 });
  } catch (e) {
    for (const h of handles) { try { h.close(); } catch {} }
    postMessage({ id, error: String(e.message ?? e).slice(0, 400) });
  }
};
