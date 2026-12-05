// The relay's request handling, independent of where it runs: `handle` gets the request and its
// dependencies (store, senders, limiters, clock, client address), so the Worker (index.ts: KV,
// fetch, Workers Rate Limiting) and the Node server (node/: a file store, HTTP/2 for APNs,
// in-memory limits) share it, and tests drive it with fakes.
//
// API (every request signed, see auth.ts; bodies are JSON, at most 4 KiB):
//   POST   /v1/notifiers                         {"public_key": b64url}  -> 200 {"notifier_id"}
//   PUT    /v1/notifiers/:nid/routes/:route      {"platform","env","token"} -> 204
//   DELETE /v1/notifiers/:nid/routes/:route      -> 204
//   DELETE /v1/notifiers/:nid                    -> 204 (forget the notifier and its routes)
//   POST   /v1/notifiers/:nid/push               {"route","badge","address"} -> 200 {"result": "sent"}
//          | 410 {"result": "unregistered"} (mapping deleted) | 404 {"result": "unknown_route"}
//          | 502 {"result": "failed", "detail"}

import { notifierIdFor, parsePublicKey, verifySignature } from "./auth";
import { b64urlDecode } from "./encoding";
import { parsePushRequest, ROUTE_RE } from "./payload";
import { APNS_TOKEN_RE, FCM_TOKEN_RE, type Sender } from "./senders";
import type { Device, Store } from "./store";

export const MAX_BODY = 4096;

/** The Workers Rate Limiting binding's shape. */
export interface Limiter {
  limit(opts: { key: string }): Promise<{ success: boolean }>;
}

export interface Deps {
  store: Store;
  apns: Sender | null;
  fcm: Sender | null;
  notifierLimiter?: Limiter;
  enrollLimiter?: Limiter;
  nowSeconds(): number;
  /** The client's address, for the enrolment limit. Default: Cloudflare's `cf-connecting-ip`
   * header (the Worker); the Node server passes the socket's address instead. */
  clientIp?(req: Request): string;
}

function json(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

function empty(status: number): Response {
  return new Response(null, { status });
}

function parseDevice(v: unknown): Device | string {
  if (!v || typeof v !== "object" || Array.isArray(v)) return "body must be a JSON object";
  const o = v as Record<string, unknown>;
  const extra = Object.keys(o).filter((k) => !["platform", "env", "token"].includes(k));
  if (extra.length) return `unknown field(s): ${extra.join(", ")}`;
  if (o.platform === "ios") {
    if (o.env !== "sandbox" && o.env !== "production") return "ios env must be sandbox or production";
    if (typeof o.token !== "string" || !APNS_TOKEN_RE.test(o.token)) return "not an APNs device token";
    return { platform: "ios", env: o.env, token: o.token };
  }
  if (o.platform === "android") {
    if (o.env !== "debug" && o.env !== "release") return "android env must be debug or release";
    if (typeof o.token !== "string" || !FCM_TOKEN_RE.test(o.token)) return "not an FCM registration token";
    return { platform: "android", env: o.env, token: o.token };
  }
  return "platform must be ios or android";
}

async function readBody(req: Request): Promise<Uint8Array | null> {
  const len = Number(req.headers.get("content-length") ?? "0");
  if (len > MAX_BODY) return null;
  const buf = new Uint8Array(await req.arrayBuffer());
  return buf.length > MAX_BODY ? null : buf;
}

function parseJson(body: Uint8Array): unknown {
  try {
    return JSON.parse(new TextDecoder().decode(body));
  } catch {
    return undefined;
  }
}

export async function handle(req: Request, deps: Deps): Promise<Response> {
  const url = new URL(req.url);
  const path = url.pathname;
  const method = req.method.toUpperCase();
  if (url.search) return json(400, { error: "no query strings" });

  const body = await readBody(req);
  if (!body) return json(413, { error: "body too large" });

  // Enrolment: the body carries the public key, and the request is signed with it.
  if (path === "/v1/notifiers" && method === "POST") {
    const ip = deps.clientIp ? deps.clientIp(req) : (req.headers.get("cf-connecting-ip") ?? "unknown");
    if (deps.enrollLimiter && !(await deps.enrollLimiter.limit({ key: ip })).success) return json(429, { error: "slow down" });
    const pk = parsePublicKey((parseJson(body) as { public_key?: unknown } | undefined)?.public_key);
    if (!pk) return json(400, { error: "public_key must be a base64url Ed25519 public key" });
    const auth = await verifySignature(pk, method, path, req.headers, body, deps.nowSeconds());
    if (!auth.ok) return json(401, { error: auth.why });
    const nid = await notifierIdFor(pk);
    if (!(await deps.store.getNotifier(nid))) {
      await deps.store.putNotifier(nid, { pk: (parseJson(body) as { public_key: string }).public_key });
    }
    return json(200, { notifier_id: nid });
  }

  const m = path.match(/^\/v1\/notifiers\/([0-9a-f]{32})(?:\/(push|routes\/([^/]+)))?$/);
  if (!m) return json(404, { error: "no such endpoint" });
  const [, nid, sub, route] = m;

  const rec = await deps.store.getNotifier(nid);
  const pk = rec ? b64urlDecode(rec.pk) : null;
  if (!pk) return json(401, { error: "unknown notifier; enrol first" });
  const auth = await verifySignature(pk, method, path, req.headers, body, deps.nowSeconds());
  if (!auth.ok) return json(401, { error: auth.why });
  if (deps.notifierLimiter && !(await deps.notifierLimiter.limit({ key: nid })).success) return json(429, { error: "slow down" });

  if (sub === undefined) {
    if (method !== "DELETE") return json(405, { error: "method not allowed" });
    await deps.store.deleteNotifier(nid);
    return empty(204);
  }

  if (route !== undefined) {
    if (!ROUTE_RE.test(route)) return json(400, { error: "bad route" });
    if (method === "DELETE") {
      await deps.store.deleteRoute(nid, route);
      return empty(204);
    }
    if (method !== "PUT") return json(405, { error: "method not allowed" });
    const device = parseDevice(parseJson(body));
    if (typeof device === "string") return json(400, { error: device });
    await deps.store.putRoute(nid, route, device);
    return empty(204);
  }

  // sub === "push"
  if (method !== "POST") return json(405, { error: "method not allowed" });
  const push = parsePushRequest(parseJson(body));
  if (typeof push === "string") return json(400, { error: push });
  const device = await deps.store.getRoute(nid, push.route);
  if (!device) return json(404, { result: "unknown_route" });
  const sender = device.platform === "ios" ? deps.apns : deps.fcm;
  if (!sender) return json(502, { result: "failed", detail: `the relay has no ${device.platform} credentials` });
  const out = await sender.send(device, push);
  if (out.kind === "sent") return json(200, { result: "sent" });
  if (out.kind === "unregistered") {
    await deps.store.deleteRoute(nid, push.route);
    return json(410, { result: "unregistered" });
  }
  return json(502, { result: "failed", detail: out.detail });
}
