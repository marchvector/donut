// The Node server path: APNs over node:http2 (a fake session stands in for Apple), the file
// store, the in-memory limits, and the HTTP server end to end with signed requests.

import { EventEmitter } from "node:events";
import { mkdtempSync, readFileSync, statSync, writeFileSync } from "node:fs";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type * as http2 from "node:http2";
import { afterEach, describe, expect, it } from "vitest";
import { FileStore } from "../src/node/file-store";
import { http2Fetch } from "../src/node/http2-fetch";
import { createRelayServer, MemoryLimiter } from "../src/node/server";
import { Apns, type Outcome, type Sender } from "../src/senders";
import { MemoryStore } from "../src/store";
import { ed25519, pkcs8Pem, signed } from "./helpers";

type Reply = { status: number; body?: string; headers?: Record<string, string> } | "hang" | "reset";

/** A fake ClientHttp2Session: records each request and answers with the next reply. */
class FakeSession extends EventEmitter {
  closed = false;
  destroyed = false;
  requests: { headers: http2.OutgoingHttpHeaders; body: string }[] = [];
  constructor(private replies: Reply[]) {
    super();
  }
  unref() {}
  close() {
    this.closed = true;
    this.emit("close");
  }
  request(headers: http2.OutgoingHttpHeaders) {
    const stream = new EventEmitter() as EventEmitter & { end(b?: string): void; close(code?: number): void };
    const rec = { headers, body: "" };
    this.requests.push(rec);
    const reply = this.replies.shift() ?? { status: 500 };
    stream.close = () => stream.emit("close");
    stream.end = (b?: string) => {
      rec.body = b ?? "";
      setImmediate(() => {
        if (reply === "hang") return;
        if (reply === "reset") {
          stream.emit("error", new Error("stream reset"));
          return;
        }
        stream.emit("response", { ":status": reply.status, ...(reply.headers ?? {}) });
        if (reply.body) stream.emit("data", Buffer.from(reply.body));
        stream.emit("end");
        stream.emit("close");
      });
    };
    return stream;
  }
}

function fakeConnect(replies: Reply[]) {
  const sessions: FakeSession[] = [];
  const origins: string[] = [];
  const connect = (origin: string) => {
    origins.push(origin);
    const s = new FakeSession(replies);
    sessions.push(s);
    return s as unknown as http2.ClientHttp2Session;
  };
  return { connect, sessions, origins };
}

describe("http2Fetch", () => {
  it("sends the request as HTTP/2 pseudo-headers and returns status, headers and body", async () => {
    const f = fakeConnect([{ status: 400, body: '{"reason":"BadDeviceToken"}', headers: { "apns-id": "abc" } }]);
    const fetch2 = http2Fetch({ connect: f.connect });
    const res = await fetch2("https://api.push.apple.com/3/device/ab12", {
      method: "POST",
      headers: { authorization: "bearer x", "apns-topic": "com.marchvector.donut", connection: "keep-alive" },
      body: '{"aps":{}}',
    });
    expect(f.origins).toEqual(["https://api.push.apple.com"]);
    const { headers, body } = f.sessions[0].requests[0];
    expect(headers[":method"]).toBe("POST");
    expect(headers[":path"]).toBe("/3/device/ab12");
    expect(headers[":authority"]).toBe("api.push.apple.com");
    expect(headers["apns-topic"]).toBe("com.marchvector.donut");
    expect(headers.authorization).toBe("bearer x");
    expect(headers.connection).toBeUndefined(); // hop-by-hop headers are illegal in HTTP/2
    expect(headers["content-length"]).toBe("10");
    expect(body).toBe('{"aps":{}}');
    expect(res.status).toBe(400);
    expect(res.headers.get("apns-id")).toBe("abc");
    expect(await res.json()).toEqual({ reason: "BadDeviceToken" });
  });

  it("reuses one session per origin and opens a new one after GOAWAY or close", async () => {
    const f = fakeConnect([{ status: 200 }, { status: 200 }, { status: 200 }, { status: 200 }]);
    const fetch2 = http2Fetch({ connect: f.connect });
    await fetch2("https://api.push.apple.com/a", { method: "POST", body: "{}" });
    await fetch2("https://api.push.apple.com/b", { method: "POST", body: "{}" });
    expect(f.sessions).toHaveLength(1);
    f.sessions[0].emit("goaway");
    await fetch2("https://api.push.apple.com/c", { method: "POST", body: "{}" });
    expect(f.sessions).toHaveLength(2);
    f.sessions[1].close();
    await fetch2("https://api.sandbox.push.apple.com/d", { method: "POST", body: "{}" });
    expect(f.origins).toEqual(["https://api.push.apple.com", "https://api.push.apple.com", "https://api.sandbox.push.apple.com"]);
  });

  it("fails a stream that errors or never answers, and refuses plain http", async () => {
    const f = fakeConnect(["reset", "hang"]);
    const fetch2 = http2Fetch({ connect: f.connect, timeoutMs: 50 });
    await expect(fetch2("https://api.push.apple.com/x", { method: "POST", body: "{}" })).rejects.toThrow(/reset/);
    await expect(fetch2("https://api.push.apple.com/y", { method: "POST", body: "{}" })).rejects.toThrow(/within 50 ms/);
    await expect(fetch2("http://api.push.apple.com/z", { method: "POST", body: "{}" })).rejects.toThrow(/https only/);
  });

  it("carries Apns.send: sent, unregistered on 410, a refreshed token after ExpiredProviderToken", async () => {
    const { pem } = await pkcs8Pem({ name: "ECDSA", namedCurve: "P-256" });
    const f = fakeConnect([
      { status: 200 },
      { status: 410, body: '{"reason":"Unregistered"}' },
      { status: 403, body: '{"reason":"ExpiredProviderToken"}' },
      { status: 200 },
    ]);
    let now = 1_800_000_000_000;
    const apns = new Apns({ keyPem: pem, keyId: "KEY123", teamId: "TEAM456", topic: "com.marchvector.donut" }, http2Fetch({ connect: f.connect }), () => now);
    const push = { route: "11111111-2222-3333-4444-555555555555", badge: 1, address: "t3" };
    expect(await apns.send({ platform: "ios", env: "production", token: "abcd" }, push)).toEqual({ kind: "sent" });
    expect(await apns.send({ platform: "ios", env: "sandbox", token: "abcd" }, push)).toEqual({ kind: "unregistered" });
    now += 1000;
    expect(await apns.send({ platform: "ios", env: "production", token: "abcd" }, push)).toEqual({ kind: "sent" });
    const reqs = f.sessions.flatMap((s) => s.requests);
    expect(reqs).toHaveLength(4);
    expect(JSON.parse(reqs[0].body).aps.badge).toBe(1);
    expect(f.origins).toEqual(["https://api.push.apple.com", "https://api.sandbox.push.apple.com"]);
    expect(reqs[3].headers.authorization).not.toBe(reqs[2].headers.authorization);
  });
});

describe("FileStore", () => {
  it("keeps records across a reopen, deletes, and writes a 0600 file atomically", async () => {
    const file = join(mkdtempSync(join(tmpdir(), "relay-store-")), "store.json");
    const s = await FileStore.open(file);
    await s.putNotifier("a".repeat(32), { pk: "PK" });
    await s.putRoute("a".repeat(32), "r1", { platform: "ios", env: "sandbox", token: "ab" });
    await Promise.all([1, 2, 3].map((i) => s.putRoute("a".repeat(32), `r${i + 1}`, { platform: "android", env: "release", token: `t${i}` })));
    expect(statSync(file).mode & 0o777).toBe(0o600);
    const again = await FileStore.open(file);
    expect(await again.getNotifier("a".repeat(32))).toEqual({ pk: "PK" });
    expect(await again.getRoute("a".repeat(32), "r4")).toEqual({ platform: "android", env: "release", token: "t3" });
    await again.deleteRoute("a".repeat(32), "r1");
    expect(await again.getRoute("a".repeat(32), "r1")).toBeNull();
    await again.deleteNotifier("a".repeat(32));
    expect(JSON.parse(readFileSync(file, "utf8"))).toEqual({ version: 1, notifiers: {}, routes: {} });
  });

  it("refuses a file that isn't a relay store", async () => {
    const dir = mkdtempSync(join(tmpdir(), "relay-store-"));
    const file = join(dir, "x.json");
    writeFileSync(file, `{"hello":1}`);
    await expect(FileStore.open(file)).rejects.toThrow(/not a relay store/);
  });
});

describe("MemoryLimiter", () => {
  it("allows N per window per key", async () => {
    let t = 0;
    const l = new MemoryLimiter(2, 1000, () => t);
    const ok = async (k: string) => (await l.limit({ key: k })).success;
    expect([await ok("a"), await ok("a"), await ok("a"), await ok("b")]).toEqual([true, true, false, true]);
    t = 1000;
    expect(await ok("a")).toBe(true);
  });
});

describe("the Node server", () => {
  const servers: import("node:http").Server[] = [];
  afterEach(() => servers.splice(0).forEach((s) => s.close()));

  async function start(deps: Partial<Parameters<typeof createRelayServer>[0]> = {}, trustProxy = false) {
    const sent: Parameters<Sender["send"]>[] = [];
    const fake: Sender = {
      async send(d, p): Promise<Outcome> {
        sent.push([d, p]);
        return { kind: "sent" };
      },
    };
    const server = createRelayServer(
      { store: new MemoryStore(), apns: fake, fcm: fake, nowSeconds: () => Math.floor(Date.now() / 1000), ...deps },
      { trustProxy },
    );
    servers.push(server);
    await new Promise<void>((r) => server.listen(0, "127.0.0.1", r));
    const base = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
    // helpers.signed builds a Request for https://relay.test; send it to this server instead.
    const send = async (req: Request, extra: Record<string, string> = {}) => {
      const headers = new Headers(req.headers);
      for (const [k, v] of Object.entries(extra)) headers.set(k, v);
      const body = req.method === "GET" ? undefined : await req.text();
      return fetch(base + new URL(req.url).pathname, { method: req.method, headers, body });
    };
    return { send, sent, base };
  }

  it("enrols, registers a route and pushes with signed requests", async () => {
    const { send, sent } = await start();
    const { priv, pk } = await ed25519();
    const now = Math.floor(Date.now() / 1000);
    const enrol = await send(await signed(priv, "POST", "/v1/notifiers", { public_key: pk }, now));
    expect(enrol.status).toBe(200);
    const { notifier_id: nid } = (await enrol.json()) as { notifier_id: string };
    const route = "11111111-2222-3333-4444-555555555555";
    const put = await send(await signed(priv, "PUT", `/v1/notifiers/${nid}/routes/${route}`, { platform: "ios", env: "sandbox", token: "abcdef" }, now));
    expect(put.status).toBe(204);
    const push = await send(await signed(priv, "POST", `/v1/notifiers/${nid}/push`, { route, badge: 2, address: "t1" }, now));
    expect(push.status).toBe(200);
    expect(await push.json()).toEqual({ result: "sent" });
    expect(sent).toEqual([[{ platform: "ios", env: "sandbox", token: "abcdef" }, { route, badge: 2, address: "t1" }]]);
    // A tampered body fails its signature.
    const bad = await send(await signed(priv, "POST", `/v1/notifiers/${nid}/push`, { route, badge: 2, address: "t1" }, now, { tamper: true }));
    expect(bad.status).toBe(401);
  });

  it("refuses big bodies, and limits enrolment by the socket's address unless told to trust the proxy", async () => {
    const { base } = await start({ enrollLimiter: new MemoryLimiter(1, 60_000) });
    const big = await fetch(`${base}/v1/notifiers`, { method: "POST", body: "x".repeat(10_000) });
    expect(big.status).toBe(413);
    // One enrolment attempt from 127.0.0.1 (refused for its missing key, past the limiter)...
    expect((await fetch(`${base}/v1/notifiers`, { method: "POST", body: "{}" })).status).toBe(400);
    // ...uses its one a minute, and a forged X-Forwarded-For doesn't get round that.
    const forged = await fetch(`${base}/v1/notifiers`, { method: "POST", headers: { "x-forwarded-for": "198.51.100.7" }, body: "{}" });
    expect(forged.status).toBe(429);
    const behind = await start({ enrollLimiter: new MemoryLimiter(1, 60_000) }, true);
    const a = await fetch(`${behind.base}/v1/notifiers`, { method: "POST", headers: { "x-forwarded-for": "198.51.100.7" }, body: "{}" });
    const b = await fetch(`${behind.base}/v1/notifiers`, { method: "POST", headers: { "x-forwarded-for": "198.51.100.8" }, body: "{}" });
    expect([a.status, b.status]).toEqual([400, 400]); // past the limiter (each its own address), refused for the missing key
  });
});
