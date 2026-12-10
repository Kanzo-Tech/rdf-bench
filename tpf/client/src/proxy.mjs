// The counting proxy both clients talk through, so requests and bytes are counted on the wire, the
// same way for each side, and not estimated: every request each listener forwards, and the bytes
// it writes to its clients' sockets (status line, headers and body, as sent) and reads from them.
// It can also hold every request for a fixed time before forwarding it, a stand-in for the round
// trip to a server that is not on localhost.
//
//   node src/proxy.mjs <control-port> <name>=<listen-port>:<target-port> ...
//
// The control port answers GET /stats (the counts per name since the last reset), GET /reset and
// GET /latency?ms=N. It runs in its own process, so its CPU is no server's.
import http from 'node:http';

const [control, ...routes] = process.argv.slice(2);
const sides = {};

for (const route of routes) {
  const [name, ports] = route.split('=');
  const [listen, target] = ports.split(':').map(Number);
  const side = (sides[name] = { requests: 0, retries: 0, bodyBytes: 0, closedOut: 0, closedIn: 0, errors: {}, live: new Set() });
  // A response that is not a success, counted by its status: the server's own, or the proxy's 502
  // for a connection the server refused or reset.
  const failed = (status) => {
    if (status >= 400) side.errors[status] = (side.errors[status] ?? 0) + 1;
  };
  const agent = new http.Agent({ keepAlive: true, maxSockets: 64 });
  const server = http.createServer((req, res) => {
    side.requests += 1;
    const forward = (retry) => {
      const up = http.request(
        { host: '127.0.0.1', port: target, method: req.method, path: req.url, headers: req.headers, agent },
        (upRes) => {
          failed(upRes.statusCode);
          res.writeHead(upRes.statusCode, upRes.statusMessage, upRes.rawHeaders);
          upRes.on('data', (c) => (side.bodyBytes += c.length));
          upRes.pipe(res);
        },
      );
      up.on('error', (e) => {
        // A kept-alive connection the server closed as it was reused: send the request again on a
        // new one, once, as a browser does for an idempotent request. It is still one request.
        if (retry && up.reusedSocket && !res.headersSent && (req.method === 'GET' || req.method === 'HEAD')) {
          side.retries += 1;
          forward(false);
        }
        else if (!res.headersSent) {
          failed(502);
          res.writeHead(502).end(String(e));
        }
        else res.destroy(e);
      });
      if (req.method === 'GET' || req.method === 'HEAD') up.end();
      else req.pipe(up);
    };
    if (latency > 0) setTimeout(() => forward(true), latency);
    else forward(true);
  });
  server.keepAliveTimeout = 60_000;
  server.on('connection', (s) => {
    s.baseOut = 0;
    s.baseIn = 0;
    side.live.add(s);
    s.on('close', () => {
      side.closedOut += s.bytesWritten - s.baseOut;
      side.closedIn += s.bytesRead - s.baseIn;
      side.live.delete(s);
    });
  });
  server.listen(listen, '127.0.0.1');
}

let latency = 0;

function stats() {
  const out = {};
  for (const [name, s] of Object.entries(sides)) {
    let wireOut = s.closedOut;
    let wireIn = s.closedIn;
    for (const k of s.live) {
      wireOut += k.bytesWritten - k.baseOut;
      wireIn += k.bytesRead - k.baseIn;
    }
    out[name] = { requests: s.requests, retries: s.retries, bytes: wireOut, body_bytes: s.bodyBytes, request_bytes: wireIn, http_errors: { ...s.errors } };
  }
  return out;
}

function reset() {
  for (const s of Object.values(sides)) {
    s.requests = 0;
    s.retries = 0;
    s.errors = {};
    s.bodyBytes = 0;
    s.closedOut = 0;
    s.closedIn = 0;
    for (const k of s.live) {
      k.baseOut = k.bytesWritten;
      k.baseIn = k.bytesRead;
    }
  }
}

http
  .createServer((req, res) => {
    const url = new URL(req.url, 'http://x');
    if (url.pathname === '/reset') reset();
    else if (url.pathname === '/latency') latency = Number(url.searchParams.get('ms') ?? 0);
    res.writeHead(200, { 'Content-Type': 'application/json' }).end(JSON.stringify({ latency, ...stats() }));
  })
  .listen(Number(control), '127.0.0.1');
