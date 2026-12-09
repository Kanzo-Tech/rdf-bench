//! E18: the graph of E17 — a subject's id its position among the subjects in lexicographic
//! order, HDT's — from one primitive, an external sort by IRI in range partitions, and a
//! merge-join over what it sorts. No hash, no map, no refusal for a collision.
//!
//! - **Bounds** (S0): `k - 1` IRIs from a sample, Spark's `RangePartitioner` or TeraSort's. They
//!   share the work out; the graph does not depend on them.
//! - **Vertices** (T1, T2): scattered by IRI range and each range sorted. A sorted range is its own
//!   dictionary: the id of its row `r` is `offset + r`. It is written as vertex chunks as it is,
//!   and read as it is by the joins. A subject twice is refused, by name.
//! - **Edges, by destination** (T3, T4): `(src IRI, dst IRI)` scattered by the destination's
//!   range, sorted by it and merge-joined against the range: `(src IRI, dst id)`, scattered by the
//!   source's range. An edge whose destination is no vertex is dropped and counted.
//! - **Edges, by source** (T5): sorted by `(src IRI, dst id)`, merge-joined against the range:
//!   `(src id, dst id)` in the order GraphAr's `ordered_by_source` wants. An edge twice is one
//!   edge, since RDF's graph is a set: after the sort the two are neighbours.
//!
//! Bounds are compared as the 16 bytes after their common prefix, a `u128`, and as strings only
//! when that ties (E1).

use std::cmp::Ordering;

use arrow_array::Array;

use super::*;

/// The IRI ranges, compared as integers where they can be.
pub struct Ranges {
    bounds: Vec<String>,
    prefix: String,
    heads: Vec<u128>,
}

impl Ranges {
    pub fn new(bounds: &[String]) -> Self {
        let prefix = match bounds.first() {
            None => String::new(),
            Some(first) => {
                let mut len = first.len();
                for b in bounds {
                    len = first
                        .bytes()
                        .zip(b.bytes())
                        .take(len)
                        .take_while(|(x, y)| x == y)
                        .count();
                }
                // A char boundary, so the prefix is a `str`.
                while !first.is_char_boundary(len) {
                    len -= 1;
                }
                first[..len].to_owned()
            }
        };
        let heads = bounds.iter().map(|b| head(&b[prefix.len()..])).collect();
        Self {
            bounds: bounds.to_vec(),
            prefix,
            heads,
        }
    }

    /// The range `key` falls in: the bounds at or below it.
    pub fn of(&self, key: &str) -> usize {
        let Some(rest) = key.strip_prefix(self.prefix.as_str()) else {
            return self.bounds.partition_point(|b| b.as_str() <= key);
        };
        let h = head(rest);
        let mut i = self.heads.partition_point(|&b| b < h);
        while i < self.heads.len() && self.heads[i] == h && self.bounds[i].as_str() <= key {
            i += 1;
        }
        i
    }
}

/// The first 16 bytes, big-endian, zero-padded: their order is the strings' while no IRI holds
/// a NUL, and a tie is settled by the strings.
fn head(s: &str) -> u128 {
    let mut b = [0u8; 16];
    let n = s.len().min(16);
    b[..n].copy_from_slice(&s.as_bytes()[..n]);
    u128::from_be_bytes(b)
}

/// The rows of `keys` in key order, and by `then` among equal keys. A key is compared as the
/// 16 bytes after the prefix every key shares, a `u128` held beside its row, and as a string only
/// when those tie: E1's comparison, applied to the sort.
fn sorted_by_key(
    keys: &arrow_array::StringArray,
    then: impl Fn(usize, usize) -> Ordering,
) -> Vec<u32> {
    let n = keys.len();
    if n == 0 {
        return Vec::new();
    }
    let first = keys.value(0).as_bytes();
    let mut shared = first.len();
    for i in 1..n {
        let k = keys.value(i).as_bytes();
        shared = first[..shared]
            .iter()
            .zip(k)
            .take_while(|(a, b)| a == b)
            .count();
        if shared == 0 {
            break;
        }
    }
    let rest = |i: usize| &keys.value(i).as_bytes()[shared..];
    let mut rows: Vec<(u128, u32)> = (0..n)
        .map(|i| {
            let r = rest(i);
            let mut b = [0u8; 16];
            let m = r.len().min(16);
            b[..m].copy_from_slice(&r[..m]);
            (u128::from_be_bytes(b), i as u32)
        })
        .collect();
    rows.sort_unstable_by(|x, y| {
        x.0.cmp(&y.0).then_with(|| {
            let (a, b) = (x.1 as usize, y.1 as usize);
            rest(a).cmp(rest(b)).then_with(|| then(a, b))
        })
    });
    rows.into_iter().map(|(_, i)| i).collect()
}

fn named_schema() -> SchemaRef {
    schema(&[("key", DataType::Utf8), ("name", DataType::Utf8)])
}

fn ends_schema() -> SchemaRef {
    schema(&[("src", DataType::Utf8), ("dst", DataType::Utf8)])
}

fn half_schema() -> SchemaRef {
    schema(&[("src", DataType::Utf8), ("dst", DataType::UInt64)])
}

/// T1 — worker `w` scatters its slice of the vertex source by IRI range.
pub fn vertices(p: &Params, w: u64, workers: u64, io: &mut dyn Io) -> Result<(Vec<u64>, u64)> {
    let k = p.k as usize;
    let ranges = Ranges::new(&p.bounds);
    let mut r = Router {
        builders: (0..k)
            .map(|_| (StringBuilder::new(), StringBuilder::new()))
            .collect::<Vec<_>>(),
        rows: vec![0; k],
        spill: Spill::new(named_schema(), k, p.lz4)?,
        limit: slot_rows(k, 90),
    };
    let build = |b: &mut (StringBuilder, StringBuilder)| -> Vec<ArrayRef> {
        vec![Arc::new(b.0.finish()), Arc::new(b.1.finish())]
    };
    let mut counts = vec![0u64; k];
    for i in slice(p.n, w, workers) {
        let key = key(i);
        let b = ranges.of(&key);
        r.builders[b].0.append_value(&key);
        r.builders[b].1.append_value(format!("name {i}"));
        r.rows[b] += 1;
        counts[b] += 1;
        r.flush_if(b, io, true, build)?;
    }
    for b in 0..k {
        r.flush_if(b, io, false, build)?;
    }
    Ok((counts, r.spill.finish(io)?))
}

/// T2 — one IRI range sorted, slot 0: its vertex chunks and its dictionary. A subject twice is
/// refused.
pub fn sort_vertices(p: &Params, io: &mut dyn Io) -> Result<(u64, u64)> {
    let batches = read_all(io, 0)?;
    if batches.is_empty() {
        return Ok((0, 0));
    }
    let all = concat_batches(&named_schema(), &batches)?;
    drop(batches);
    let keys = all.column(0).as_string::<i32>();
    let order = sorted_by_key(keys, |_, _| Ordering::Equal);
    if let Some(w) = order
        .windows(2)
        .find(|w| keys.value(w[0] as usize) == keys.value(w[1] as usize))
    {
        return Err(format!("the subject `{}` twice", keys.value(w[0] as usize)).into());
    }
    let mut spill = Spill::new(named_schema(), 1, p.lz4)?;
    for chunk in order.chunks(BATCH) {
        spill.write(
            0,
            &take_record_batch(&all, &UInt32Array::from(chunk.to_vec()))?,
            io,
        )?;
    }
    Ok((all.num_rows() as u64, spill.finish(io)?))
}

/// T3 — worker `w` scatters its slice of the edge source by the destination's IRI range.
pub fn edges(p: &Params, w: u64, workers: u64, io: &mut dyn Io) -> Result<(u64, u64)> {
    let k = p.k as usize;
    let ranges = Ranges::new(&p.bounds);
    let mut r = Router {
        builders: (0..k)
            .map(|_| (StringBuilder::new(), StringBuilder::new()))
            .collect::<Vec<_>>(),
        rows: vec![0; k],
        spill: Spill::new(ends_schema(), k, p.lz4)?,
        limit: slot_rows(k, 120),
    };
    let build = |b: &mut (StringBuilder, StringBuilder)| -> Vec<ArrayRef> {
        vec![Arc::new(b.0.finish()), Arc::new(b.1.finish())]
    };
    for j in slice(p.m, w, workers) {
        let (s, d) = edge(j, p.n);
        let kd = key(d);
        let b = ranges.of(&kd);
        r.builders[b].0.append_value(key(s));
        r.builders[b].1.append_value(&kd);
        r.rows[b] += 1;
        r.flush_if(b, io, true, build)?;
    }
    for b in 0..k {
        r.flush_if(b, io, false, build)?;
    }
    Ok((slice(p.m, w, workers).count() as u64, r.spill.finish(io)?))
}

/// The merge-join: `refs` in key order against a sorted range numbered from `offset`; `hit`
/// takes each ref's position in `refs` and its id, and the refs that name no vertex are counted.
fn merge<'r>(
    vertices: &[RecordBatch],
    offset: u64,
    refs: impl Iterator<Item = &'r str>,
    mut hit: impl FnMut(usize, u64) -> Result<()>,
) -> Result<u64> {
    let mut vs = vertices.iter().flat_map(|b| {
        let keys = b.column(0).as_string::<i32>();
        (0..b.num_rows()).map(move |r| keys.value(r))
    });
    let (mut v, mut id, mut dropped) = (vs.next(), offset, 0);
    for (i, key) in refs.enumerate() {
        while matches!(v, Some(vk) if vk < key) {
            v = vs.next();
            id += 1;
        }
        if v == Some(key) {
            hit(i, id)?;
        } else {
            dropped += 1;
        }
    }
    Ok(dropped)
}

/// T4 — IRI range `b`, numbered from `offset`: input 0 its sorted vertices, input 1 the edges
/// whose destination falls in it. Sorted by destination and merge-joined: `(src IRI, dst id)`
/// scattered by the source's range. Answers the edges whose destination is no vertex.
pub fn by_destination(p: &Params, offset: u64, io: &mut dyn Io) -> Result<(u64, u64)> {
    let k = p.k as usize;
    let ranges = Ranges::new(&p.bounds);
    let vertices = read_all(io, 0)?;
    let edges = read_all(io, 1)?;
    let mut r = Router {
        builders: (0..k)
            .map(|_| (StringBuilder::new(), UInt64Builder::new()))
            .collect::<Vec<_>>(),
        rows: vec![0; k],
        spill: Spill::new(half_schema(), k, p.lz4)?,
        limit: slot_rows(k, 70),
    };
    let build = |b: &mut (StringBuilder, UInt64Builder)| -> Vec<ArrayRef> {
        vec![Arc::new(b.0.finish()), Arc::new(b.1.finish())]
    };
    if edges.is_empty() {
        return Ok((0, r.spill.finish(io)?));
    }
    let edges = concat_batches(&ends_schema(), &edges)?;
    let src = edges.column(0).as_string::<i32>();
    let dst = edges.column(1).as_string::<i32>();
    let order = sorted_by_key(dst, |_, _| Ordering::Equal);
    let dropped = merge(
        &vertices,
        offset,
        order.iter().map(|&i| dst.value(i as usize)),
        |i, id| {
            let s = src.value(order[i] as usize);
            let c = ranges.of(s);
            r.builders[c].0.append_value(s);
            r.builders[c].1.append_value(id);
            r.rows[c] += 1;
            r.flush_if(c, io, true, build)
        },
    )?;
    for c in 0..k {
        r.flush_if(c, io, false, build)?;
    }
    Ok((dropped, r.spill.finish(io)?))
}

/// T5 — IRI range `b`, numbered from `offset`: input 0 its sorted vertices, input 1 the edges
/// whose source falls in it, as `(src IRI, dst id)`. Sorted by both and merge-joined: `(src,
/// dst)` by id, slot 0, the run S6 writes, with an edge twice kept once. Answers the edges, those
/// whose source is no vertex, and E16's order-free print by id.
pub fn by_source(p: &Params, offset: u64, io: &mut dyn Io) -> Result<(u64, u64, u64, u64)> {
    let vertices = read_all(io, 0)?;
    let edges = read_all(io, 1)?;
    let out = schema(&[
        (SRC_INDEX_COL, DataType::Int64),
        (DST_INDEX_COL, DataType::Int64),
    ]);
    let mut spill = Spill::new(out.clone(), 1, p.lz4)?;
    if edges.is_empty() {
        return Ok((0, 0, 0, spill.finish(io)?));
    }
    let edges = concat_batches(&half_schema(), &edges)?;
    let src = edges.column(0).as_string::<i32>();
    let dst = edges.column(1).as_primitive::<UInt64Type>().values();
    let order = sorted_by_key(src, |a, b| dst[a].cmp(&dst[b]));
    let mut pairs: Vec<(u64, u64)> = Vec::with_capacity(order.len());
    let dropped = merge(
        &vertices,
        offset,
        order.iter().map(|&i| src.value(i as usize)),
        |i, id| {
            let pair = (id, dst[order[i] as usize]);
            if pairs.last() != Some(&pair) {
                pairs.push(pair);
            }
            Ok(())
        },
    )?;
    drop(order);
    drop(edges);
    let mut print = 0u64;
    for chunk in pairs.chunks(BATCH) {
        for &(s, d) in chunk {
            print = print.wrapping_add(mix((s << 32) ^ d));
        }
        let s = Int64Array::from_iter_values(chunk.iter().map(|e| e.0 as i64));
        let d = Int64Array::from_iter_values(chunk.iter().map(|e| e.1 as i64));
        spill.write(
            0,
            &RecordBatch::try_new(out.clone(), vec![Arc::new(s), Arc::new(d)])?,
            io,
        )?;
    }
    Ok((pairs.len() as u64, dropped, print, spill.finish(io)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_range_is_the_one_strings_give() {
        let keys: Vec<String> = (0..20_000).map(key).collect();
        let bounds = s0_bounds(20_000, 37);
        let ranges = Ranges::new(&bounds);
        let odd = [
            "",
            "http://example.org/",
            "http://example.org/person/",
            "http://example.org/person/0",
            "zzz",
            "http://example.org/person/ffffffffffffffffffffffffffffffffff",
        ];
        for k in keys
            .iter()
            .map(String::as_str)
            .chain(bounds.iter().map(String::as_str))
            .chain(odd)
        {
            assert_eq!(
                ranges.of(k),
                bounds.partition_point(|b| b.as_str() <= k),
                "{k}"
            );
        }
    }
}

/// E2's variant, measured apart: what front coding inside a run would save on the spill. One run
/// of T3 (`(src IRI, dst IRI)` of one destination range, a batch at a time as the router flushes)
/// in Arrow IPC with LZ4, as written, against the same batches sorted by destination with each
/// key cut to the bytes it does not share with the one before (a `UInt8` of the shared length
/// beside it), HDT's PFC without blocks. `cargo test --release -- --ignored --nocapture front`.
#[cfg(test)]
mod front {
    use super::*;
    use arrow_array::UInt8Array;

    fn ipc(batches: &[RecordBatch]) -> usize {
        let mut io = Sink(0);
        let mut spill = Spill::new(batches[0].schema(), 1, true).unwrap();
        for b in batches {
            spill.write(0, b, &mut io).unwrap();
        }
        spill.finish(&mut io).unwrap() as usize
    }

    struct Sink(usize);
    impl Io for Sink {
        fn inputs(&mut self, _: u32) -> Vec<Vec<u8>> {
            Vec::new()
        }
        fn append(&mut self, _: u32, b: &[u8]) {
            self.0 += b.len();
        }
        fn output(&mut self, _: &str, _: &[u8]) {}
    }

    fn coded(keys: &[&str]) -> (UInt8Array, arrow_array::StringArray) {
        let mut prev = "";
        let mut shared = Vec::with_capacity(keys.len());
        let mut rest = Vec::with_capacity(keys.len());
        for &k in keys {
            let s = prev
                .bytes()
                .zip(k.bytes())
                .take_while(|(a, b)| a == b)
                .count()
                .min(255);
            shared.push(s as u8);
            rest.push(&k[s..]);
            prev = k;
        }
        (UInt8Array::from(shared), arrow_array::StringArray::from(rest))
    }

    #[test]
    #[ignore]
    fn front_coding_on_the_spill() {
        let (n, m, k) = (8_000_000u64, 40_000_000u64, 16u64);
        let bounds = s0_bounds(n, k);
        let ranges = Ranges::new(&bounds);
        let (mut src, mut dst) = (Vec::new(), Vec::new());
        for j in 0..m / 4 {
            let (s, d) = edge(j, n);
            let kd = key(d);
            if ranges.of(&kd) == 3 {
                src.push(key(s));
                dst.push(kd);
            }
        }
        let rows = slot_rows(k as usize, 120);
        let mut plain = Vec::new();
        let mut front = Vec::new();
        let fs = schema(&[
            ("src_shared", DataType::UInt8),
            ("src", DataType::Utf8),
            ("dst_shared", DataType::UInt8),
            ("dst", DataType::Utf8),
        ]);
        for c in (0..src.len()).step_by(rows) {
            let e = (c + rows).min(src.len());
            let (s, d) = (&src[c..e], &dst[c..e]);
            plain.push(
                RecordBatch::try_new(
                    ends_schema(),
                    vec![
                        Arc::new(arrow_array::StringArray::from_iter_values(s)),
                        Arc::new(arrow_array::StringArray::from_iter_values(d)),
                    ],
                )
                .unwrap(),
            );
            let mut order: Vec<usize> = (0..s.len()).collect();
            order.sort_unstable_by(|&a, &b| d[a].cmp(&d[b]));
            let ds: Vec<&str> = order.iter().map(|&i| d[i].as_str()).collect();
            let ss: Vec<&str> = order.iter().map(|&i| s[i].as_str()).collect();
            let (a, b) = coded(&ss);
            let (x, y) = coded(&ds);
            front.push(
                RecordBatch::try_new(
                    fs.clone(),
                    vec![Arc::new(a), Arc::new(b), Arc::new(x), Arc::new(y)],
                )
                .unwrap(),
            );
        }
        let (p, f) = (ipc(&plain), ipc(&front));
        println!(
            "{} edges of one range, batches of {rows}: IPC+LZ4 {:.1} B/edge, front-coded {:.1} B/edge",
            src.len(),
            p as f64 / src.len() as f64,
            f as f64 / src.len() as f64
        );
    }
}
