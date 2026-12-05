// A `fetch` for APNs over node:http2. APNs speaks only HTTP/2, and Node's own fetch (undici)
// talks HTTP/1.1 unless told otherwise, so the Node server hands this to `Apns` instead. It does
// only what `Apns.send` needs: a request with a string body to an https origin, the status, the
// headers and the body back. One session per origin is kept and reused (Apple asks providers to
// keep connections open rather than reconnect per push); a session that closes, errors or gets a
// GOAWAY is dropped and the next request opens a new one.

import * as http2 from "node:http2";

export type Connect = (origin: string) => http2.ClientHttp2Session;

export interface Http2FetchOptions {
  /** Opens a session (tests pass a fake). Default: `http2.connect`. */
  connect?: Connect;
  /** Per request, from sending to the end of the body. Default 15 s. */
  timeoutMs?: number;
  /** The largest response body kept. Default 64 KiB (APNs answers with a few bytes of JSON). */
  maxBody?: number;
}

const HOP_BY_HOP = new Set(["connection", "keep-alive", "transfer-encoding", "upgrade", "host"]);

export function http2Fetch(opts: Http2FetchOptions = {}): typeof fetch {
  const connect = opts.connect ?? ((origin: string) => http2.connect(origin));
  const timeoutMs = opts.timeoutMs ?? 15_000;
  const maxBody = opts.maxBody ?? 64 * 1024;
  const sessions = new Map<string, http2.ClientHttp2Session>();

  function session(origin: string): http2.ClientHttp2Session {
    const open = sessions.get(origin);
    if (open && !open.closed && !open.destroyed) return open;
    const s = connect(origin);
    const forget = () => {
      if (sessions.get(origin) === s) sessions.delete(origin);
    };
    s.on("close", forget);
    s.on("goaway", forget);
    s.on("error", forget);
    // Don't keep the process alive just for an idle connection.
    s.unref?.();
    sessions.set(origin, s);
    return s;
  }

  const fn = async (input: string | URL | Request, init: RequestInit = {}): Promise<Response> => {
    const url = new URL(typeof input === "string" || input instanceof URL ? String(input) : input.url);
    if (url.protocol !== "https:") throw new Error("http2Fetch: https only");
    const method = (init.method ?? "GET").toUpperCase();
    const body = init.body == null ? undefined : typeof init.body === "string" ? init.body : null;
    if (body === null) throw new Error("http2Fetch: string bodies only");
    const headers: http2.OutgoingHttpHeaders = { ":method": method, ":path": url.pathname + url.search, ":scheme": "https", ":authority": url.host };
    new Headers(init.headers ?? {}).forEach((v, k) => {
      if (!HOP_BY_HOP.has(k)) headers[k] = v;
    });
    if (body !== undefined) headers["content-length"] = String(Buffer.byteLength(body));

    const s = session(url.origin);
    return new Promise<Response>((resolve, reject) => {
      let done = false;
      const finish = (err: Error | null, res?: Response) => {
        if (done) return;
        done = true;
        clearTimeout(timer);
        if (err) reject(err);
        else resolve(res!);
      };
      let stream: http2.ClientHttp2Stream;
      try {
        stream = s.request(headers);
      } catch (e) {
        // A session that died between the check and the request: drop it, the caller retries.
        sessions.delete(url.origin);
        reject(e instanceof Error ? e : new Error(String(e)));
        return;
      }
      const timer = setTimeout(() => {
        finish(new Error(`http2Fetch: no answer from ${url.host} within ${timeoutMs} ms`));
        stream.close(http2.constants.NGHTTP2_CANCEL);
      }, timeoutMs);
      let status = 0;
      const resHeaders = new Headers();
      const chunks: Buffer[] = [];
      let size = 0;
      stream.on("response", (h) => {
        status = Number(h[":status"] ?? 0);
        for (const [k, v] of Object.entries(h)) {
          if (k.startsWith(":") || v === undefined) continue;
          resHeaders.set(k, Array.isArray(v) ? v.join(", ") : String(v));
        }
      });
      stream.on("data", (c: Buffer) => {
        size += c.length;
        if (size <= maxBody) chunks.push(c);
      });
      stream.on("end", () => {
        if (!status) return finish(new Error("http2Fetch: the stream ended without a response"));
        const nullBody = status === 204 || status === 304 || method === "HEAD";
        finish(null, new Response(nullBody ? null : Buffer.concat(chunks), { status, headers: resHeaders }));
      });
      stream.on("error", (e: Error) => finish(e));
      stream.on("close", () => finish(new Error("http2Fetch: the stream closed before its end")));
      stream.end(body);
    });
  };
  return fn as typeof fetch;
}
