"""The GAR client's engine: DuckDB, reading the graph's files over plain HTTP, one of two ways.

  python gar_engine.py [--http fsspec|httpfs]

`httpfs`: DuckDB's own `httpfs` extension (INSTALL httpfs; LOAD httpfs), the URLs `http://…` as
they are, its settings left at their defaults but for the external file cache, off in both modes.

`fsspec` (the default): the first host could not install httpfs, since DuckDB fetches it from
extensions.duckdb.org, which that host's egress refused (see ../README.md). So DuckDB reads HTTP
through the hook it offers for any file system, an fsspec file system (`register_filesystem`):
`Web` below, which does what httpfs does for a plain HTTP server and nothing more — a HEAD for a
file's size when DuckDB opens it, and one ranged GET for each read DuckDB makes, of exactly the
bytes it asks for, with no read-ahead and no cache (fsspec's `none` cache). Each DuckDB thread has
its own keep-alive connection. A URL `web://host:port/path` is `http://host:port/path`.

The host (src/gar.mjs) talks to it in JSON lines on stdin and stdout:

  {"op": "reset"}                 a new database: nothing cached from any earlier query
  {"op": "query", "sql": ...}     the answer in columns: {"columns": {name: [values]}, "rows": n}
  {"op": "count", "sql": ...}     run streaming: {"rows": n, "first_ms": t, "total_ms": t}, where
                                  first_ms is when the first non-empty batch arrived

Every answer also carries "ok"; a failure is {"ok": false, "error": ...}.
"""

import base64
import datetime
import decimal
import email.utils
import http.client
import json
import sys
import threading
import time

import duckdb
import fsspec
from fsspec.spec import AbstractBufferedFile, AbstractFileSystem


class Web(AbstractFileSystem):
    protocol = "web"
    cachable = False

    def __init__(self, **kwargs):
        super().__init__(**kwargs)
        self._local = threading.local()
        self._opened = {}

    def _conn(self, host):
        conns = getattr(self._local, "conns", None)
        if conns is None:
            conns = self._local.conns = {}
        c = conns.get(host)
        if c is None:
            c = conns[host] = http.client.HTTPConnection(host, timeout=600)
        return c

    def _request(self, method, path, headers):
        host, _, rest = self._strip_protocol(path).partition("/")
        for attempt in (0, 1):
            c = self._conn(host)
            try:
                c.request(method, "/" + rest, headers=headers)
                r = c.getresponse()
                return r.status, dict((k.lower(), v) for k, v in r.getheaders()), r.read()
            except (http.client.RemoteDisconnected, ConnectionResetError, BrokenPipeError):
                # A keep-alive connection the server closed: open a new one, once.
                c.close()
                self._local.conns.pop(host, None)
                if attempt:
                    raise

    @classmethod
    def _strip_protocol(cls, path):
        return path[len("web://"):] if path.startswith("web://") else path.lstrip("/")

    def head(self, path):
        status, headers, _ = self._request("HEAD", path, {})
        if status != 200:
            raise FileNotFoundError(path)
        modified = headers.get("last-modified")
        return {
            "name": path,
            "size": int(headers["content-length"]),
            "type": "file",
            "modified": email.utils.parsedate_to_datetime(modified) if modified else None,
        }

    def info(self, path, **kwargs):
        # While a file is open, DuckDB asks its size and time again and again (through fsspec's
        # `size` and `modified`); httpfs answers them from the one HEAD that opened the file, and so
        # does this. A file not open is asked anew: nothing is kept across opens.
        held = self._opened.get(self._strip_protocol(path))
        return held[0] if held else self.head(path)

    def modified(self, path):
        return self.info(path)["modified"] or datetime.datetime.fromtimestamp(0, datetime.UTC)

    def ls(self, path, detail=True, **kwargs):
        raise NotImplementedError("a plain HTTP server lists nothing")

    def glob(self, path, **kwargs):
        # Every file is named, never globbed: a name is the one file it names, as httpfs reads it.
        return [path]

    def exists(self, path, **kwargs):
        return True

    def _open(self, path, mode="rb", **kwargs):
        key = self._strip_protocol(path)
        held = self._opened.get(key)
        if held:
            held[1] += 1
        else:
            held = self._opened[key] = [self.head(path), 1]
        return WebFile(self, path, mode, size=held[0]["size"], cache_type="none", block_size=0)

    def release(self, path):
        key = self._strip_protocol(path)
        held = self._opened.get(key)
        if held:
            held[1] -= 1
            if held[1] == 0:
                del self._opened[key]

    def fetch(self, path, start, end):
        status, _, body = self._request("GET", path, {"Range": f"bytes={start}-{end - 1}"})
        if status != 206:
            raise OSError(f"{path}: HTTP {status} for a range")
        return body


class WebFile(AbstractBufferedFile):
    def __init__(self, fs, path, mode, size, **kwargs):
        self.size = size
        super().__init__(fs, path, mode, size=size, **kwargs)

    def close(self):
        if not self.closed:
            self.fs.release(self.path)
        super().close()

    def _fetch_range(self, start, end):
        if start >= end:
            return b""
        return self.fs.fetch(self.path, start, end)


def jsonable(v):
    if isinstance(v, (bytes, bytearray, memoryview)):
        return {"$bytes": base64.b64encode(bytes(v)).decode()}
    if isinstance(v, (datetime.date, datetime.datetime, datetime.time)):
        return v.isoformat()
    if isinstance(v, decimal.Decimal):
        return str(v)
    if isinstance(v, dict):
        return {k: jsonable(x) for k, x in v.items()}
    if isinstance(v, (list, tuple)):
        return [jsonable(x) for x in v]
    return v


HTTP = sys.argv[sys.argv.index("--http") + 1] if "--http" in sys.argv else "fsspec"
if HTTP not in ("fsspec", "httpfs"):
    raise SystemExit(f"--http {HTTP}: fsspec or httpfs")
if HTTP == "httpfs":
    duckdb.connect(":memory:").execute("INSTALL httpfs")


def fresh():
    con = duckdb.connect(":memory:")
    if HTTP == "httpfs":
        con.execute("LOAD httpfs")
    else:
        con.register_filesystem(Web())
    # No cache across queries: DuckDB 1.3+ keeps remote file data in its buffer pool otherwise.
    con.execute("SET enable_external_file_cache = false")
    con.execute("SET autoinstall_known_extensions = false")
    con.execute("SET autoload_known_extensions = false")
    return con


def main():
    con = fresh()
    out = sys.stdout
    for line in sys.stdin:
        msg = json.loads(line)
        try:
            op = msg["op"]
            if op == "reset":
                con.close()
                con = fresh()
                answer = {}
            elif op == "query":
                cur = con.execute(msg["sql"])
                names = [d[0] for d in cur.description] if cur.description else []
                rows = cur.fetchall()
                answer = {
                    "rows": len(rows),
                    "columns": {n: [jsonable(r[i]) for r in rows] for i, n in enumerate(names)},
                }
            elif op == "count":
                start = time.perf_counter()
                cur = con.execute(msg["sql"])
                n, first = 0, None
                while rows := cur.fetchmany(2048):
                    if first is None:
                        first = time.perf_counter()
                    n += len(rows)
                end = time.perf_counter()
                answer = {
                    "rows": n,
                    "first_ms": None if first is None else (first - start) * 1000,
                    "total_ms": (end - start) * 1000,
                }
            elif op == "version":
                answer = {"duckdb": duckdb.__version__, "http": HTTP}
                if HTTP == "httpfs":
                    answer["httpfs"] = con.execute(
                        "SELECT extension_version FROM duckdb_extensions() WHERE extension_name = 'httpfs'"
                    ).fetchone()[0]
                else:
                    answer["fsspec"] = fsspec.__version__
            else:
                raise ValueError(f"unknown op {op}")
            answer["ok"] = True
        except Exception as e:  # noqa: BLE001 - the host reports it
            answer = {"ok": False, "error": f"{type(e).__name__}: {e}"}
        out.write(json.dumps(answer) + "\n")
        out.flush()


if __name__ == "__main__":
    main()
