// The relay as a plain Node (>= 20) HTTP server: the same `handle` as the Worker, with a file
// store, APNs over node:http2 and in-memory rate limits. main.ts reads the configuration and
// starts it; tests start it with fakes. Put it behind a TLS-terminating proxy (Caddy, nginx):
// it speaks plain HTTP on the address it is given (README.md, "Node server").

import * as http from "node:http";
import { handle, MAX_BODY, type Deps, type Limiter } from "../relay";

/** A fixed-window limit per key (what Workers Rate Limiting's `simple` does), in memory. */
export class MemoryLimiter implements Limiter {
  private windows = new Map<string, { start: number; count: number }>();

  constructor(private limitPerPeriod: number, private periodMs: number, private now: () => number = Date.now) {}

  async limit({ key }: { key: string }): Promise<{ success: boolean }> {
    const t = this.now();
    let w = this.windows.get(key);
    if (!w || t - w.start >= this.periodMs) {
      w = { start: t, count: 0 };
      this.windows.set(key, w);
      // Forget windows that have ended, so the map can't grow without bound.
      if (this.windows.size > 10_000) {
        for (const [k, v] of this.windows) if (t - v.start >= this.periodMs) this.windows.delete(k);
      }
    }
    w.count++;
    return { success: w.count <= this.limitPerPeriod };
  }
}

export interface NodeOptions {
  /** Take the client address from the last `X-Forwarded-For` hop (only behind your own proxy). */
  trustProxy?: boolean;
}

function clientAddress(req: http.IncomingMessage, trustProxy: boolean): string {
  if (trustProxy) {
    const xff = req.headers["x-forwarded-for"];
    const last = (Array.isArray(xff) ? xff.join(",") : (xff ?? "")).split(",").map((s) => s.trim()).filter(Boolean).pop();
    if (last) return last;
  }
  return req.socket.remoteAddress ?? "unknown";
}

/** Keep at most MAX_BODY + 1 bytes (`handle` refuses anything longer); the rest is read and
 * dropped, so the client still gets its 413 (the request timeout bounds how long that takes). */
async function readBody(req: http.IncomingMessage): Promise<Buffer> {
  const chunks: Buffer[] = [];
  let kept = 0;
  for await (const c of req as AsyncIterable<Buffer>) {
    if (kept > MAX_BODY) continue;
    const take = c.subarray(0, MAX_BODY + 1 - kept);
    chunks.push(take);
    kept += take.length;
  }
  return Buffer.concat(chunks);
}

export function createRelayServer(deps: Omit<Deps, "clientIp">, opts: NodeOptions = {}): http.Server {
  const server = http.createServer(async (req, res) => {
    try {
      const ip = clientAddress(req, opts.trustProxy ?? false);
      const method = (req.method ?? "GET").toUpperCase();
      const body = method === "GET" || method === "HEAD" ? undefined : await readBody(req);
      const headers = new Headers();
      for (const [k, v] of Object.entries(req.headers)) {
        if (v === undefined || k.startsWith(":")) continue;
        headers.set(k, Array.isArray(v) ? v.join(", ") : v);
      }
      // `content-length` as sent could disagree with what was read (a cut body): drop it, so
      // `handle` measures the bytes it got.
      headers.delete("content-length");
      const request = new Request(`http://relay.local${req.url ?? "/"}`, { method, headers, body });
      const response = await handle(request, { ...deps, clientIp: () => ip });
      const out = Buffer.from(await response.arrayBuffer());
      const h: Record<string, string> = {};
      response.headers.forEach((v, k) => (h[k] = v));
      res.writeHead(response.status, { ...h, "content-length": String(out.length) });
      res.end(out);
    } catch {
      // No details: an exception message could carry a token.
      if (!res.headersSent) res.writeHead(500, { "content-type": "application/json" });
      res.end(JSON.stringify({ error: "internal error" }));
    }
  });
  // Slow clients don't hold sockets open.
  server.requestTimeout = 10_000;
  server.headersTimeout = 5_000;
  server.keepAliveTimeout = 5_000;
  return server;
}
