// The GAR side's server: a dumb static file server, with no logic but HTTP's own. GET and HEAD of
// a file under the root, whole or one byte range (RFC 9110 §14), with Content-Length, Accept-Ranges
// and Last-Modified; nothing is listed, compressed or cached.
//
//   node src/static.mjs <root> <port>
import { createReadStream } from 'node:fs';
import { stat } from 'node:fs/promises';
import http from 'node:http';
import { join, normalize } from 'node:path';

const [root, port] = process.argv.slice(2);

http
  .createServer(async (req, res) => {
    const path = normalize(decodeURIComponent(new URL(req.url, 'http://x').pathname));
    if (path.includes('..') || (req.method !== 'GET' && req.method !== 'HEAD')) {
      res.writeHead(400).end();
      return;
    }
    const file = join(root, path);
    let size, mtime;
    try {
      const s = await stat(file);
      if (!s.isFile()) throw new Error('not a file');
      ({ size, mtime } = s);
    } catch {
      res.writeHead(404, { 'Content-Length': 0 }).end();
      return;
    }
    const headers = { 'Accept-Ranges': 'bytes', 'Last-Modified': mtime.toUTCString() };
    let start = 0;
    let end = size - 1;
    let status = 200;
    const range = /^bytes=(\d*)-(\d*)$/.exec(req.headers.range ?? '');
    if (range && (range[1] || range[2])) {
      if (range[1]) {
        start = Number(range[1]);
        if (range[2]) end = Math.min(Number(range[2]), size - 1);
      } else {
        start = Math.max(0, size - Number(range[2]));
      }
      if (start > end || start >= size) {
        res.writeHead(416, { 'Content-Range': `bytes */${size}`, 'Content-Length': 0 }).end();
        return;
      }
      status = 206;
      headers['Content-Range'] = `bytes ${start}-${end}/${size}`;
    }
    headers['Content-Length'] = end - start + 1;
    res.writeHead(status, headers);
    if (req.method === 'HEAD' || size === 0) res.end();
    else createReadStream(file, { start, end }).pipe(res);
  })
  .listen(Number(port), '127.0.0.1');
