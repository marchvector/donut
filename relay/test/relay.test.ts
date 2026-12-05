import { beforeEach, describe, expect, it } from "vitest";
import { notifierIdFor } from "../src/auth";
import { b64urlDecode } from "../src/encoding";
import type { PushRequest } from "../src/payload";
import { handle, type Deps, type Limiter } from "../src/relay";
import type { Outcome, Sender } from "../src/senders";
import { MemoryStore, type Device } from "../src/store";
import { ed25519, signed } from "./helpers";

const NOW = 1_800_000_000;
const APNS_TOKEN = "ab".repeat(32);
const FCM_TOKEN = "dGVzdA:APA91bH-x_y";

class FakeSender implements Sender {
  sent: { device: Device; push: PushRequest }[] = [];
  next: Outcome = { kind: "sent" };
  async send(device: Device, push: PushRequest) {
    this.sent.push({ device, push });
    return this.next;
  }
}

class CountingLimiter implements Limiter {
  counts = new Map<string, number>();
  constructor(private max: number) {}
  async limit({ key }: { key: string }) {
    const n = (this.counts.get(key) ?? 0) + 1;
    this.counts.set(key, n);
    return { success: n <= this.max };
  }
}

let store: MemoryStore, apns: FakeSender, fcm: FakeSender, deps: Deps, me: { priv: CryptoKey; pk: string }, nid: string;

async function enrol() {
  const res = await handle(await signed(me.priv, "POST", "/v1/notifiers", { public_key: me.pk }, NOW), deps);
  expect(res.status).toBe(200);
  return ((await res.json()) as { notifier_id: string }).notifier_id;
}

beforeEach(async () => {
  store = new MemoryStore();
  apns = new FakeSender();
  fcm = new FakeSender();
  deps = { store, apns, fcm, nowSeconds: () => NOW };
  me = await ed25519();
  nid = await notifierIdFor(b64urlDecode(me.pk)!);
});

describe("enrolment", () => {
  it("derives the id from the key, idempotently, and keeps only the public key", async () => {
    expect(await enrol()).toBe(nid);
    expect(await enrol()).toBe(nid);
    expect([...store.notifiers.entries()]).toEqual([[nid, { pk: me.pk }]]);
  });

  it("needs proof of the private key", async () => {
    const other = await ed25519();
    const res = await handle(await signed(other.priv, "POST", "/v1/notifiers", { public_key: me.pk }, NOW), deps);
    expect(res.status).toBe(401);
    expect(store.notifiers.size).toBe(0);
  });

  it("is rate limited per client IP", async () => {
    deps.enrollLimiter = new CountingLimiter(1);
    await enrol();
    const res = await handle(await signed(me.priv, "POST", "/v1/notifiers", { public_key: me.pk }, NOW), deps);
    expect(res.status).toBe(429);
  });
});

describe("routes", () => {
  it("registers, replaces and deletes a device per (notifier, route)", async () => {
    await enrol();
    const path = `/v1/notifiers/${nid}/routes/route-1`;
    expect((await handle(await signed(me.priv, "PUT", path, { platform: "ios", env: "production", token: APNS_TOKEN }, NOW), deps)).status).toBe(204);
    expect(await store.getRoute(nid, "route-1")).toEqual({ platform: "ios", env: "production", token: APNS_TOKEN });
    expect((await handle(await signed(me.priv, "PUT", path, { platform: "android", env: "release", token: FCM_TOKEN }, NOW), deps)).status).toBe(204);
    expect((await store.getRoute(nid, "route-1"))?.platform).toBe("android");
    expect((await handle(await signed(me.priv, "DELETE", path, undefined, NOW), deps)).status).toBe(204);
    expect(await store.getRoute(nid, "route-1")).toBeNull();
  });

  it("refuses bad devices and extra fields", async () => {
    await enrol();
    const path = `/v1/notifiers/${nid}/routes/r`;
    for (const body of [
      { platform: "ios", env: "production", token: "not hex" },
      { platform: "ios", env: "debug", token: APNS_TOKEN },
      { platform: "android", env: "release", token: "a b" },
      { platform: "windows", env: "x", token: "y" },
      { platform: "ios", env: "production", token: APNS_TOKEN, label: "Someone's iPhone" },
    ]) {
      expect((await handle(await signed(me.priv, "PUT", path, body, NOW), deps)).status).toBe(400);
    }
    expect(store.routes.size).toBe(0);
  });

  it("can't touch another notifier's routes", async () => {
    await enrol();
    const other = await ed25519();
    const path = `/v1/notifiers/${nid}/routes/r`;
    const res = await handle(await signed(other.priv, "PUT", path, { platform: "ios", env: "production", token: APNS_TOKEN }, NOW), deps);
    expect(res.status).toBe(401);
  });

  it("forgetting a notifier removes its key and all its routes", async () => {
    await enrol();
    await handle(await signed(me.priv, "PUT", `/v1/notifiers/${nid}/routes/a`, { platform: "ios", env: "sandbox", token: APNS_TOKEN }, NOW), deps);
    await handle(await signed(me.priv, "PUT", `/v1/notifiers/${nid}/routes/b`, { platform: "android", env: "debug", token: FCM_TOKEN }, NOW), deps);
    expect((await handle(await signed(me.priv, "DELETE", `/v1/notifiers/${nid}`, undefined, NOW), deps)).status).toBe(204);
    expect(store.routes.size + store.notifiers.size).toBe(0);
  });
});

describe("push", () => {
  const push = (route = "route-1") => ({ route, badge: 2, address: "t1" });

  beforeEach(async () => {
    await enrol();
    await handle(await signed(me.priv, "PUT", `/v1/notifiers/${nid}/routes/route-1`, { platform: "ios", env: "production", token: APNS_TOKEN }, NOW), deps);
    await handle(await signed(me.priv, "PUT", `/v1/notifiers/${nid}/routes/route-2`, { platform: "android", env: "release", token: FCM_TOKEN }, NOW), deps);
  });

  it("forwards to the sender for the route's platform", async () => {
    const res = await handle(await signed(me.priv, "POST", `/v1/notifiers/${nid}/push`, push(), NOW), deps);
    expect(res.status).toBe(200);
    expect(await res.json()).toEqual({ result: "sent" });
    expect(apns.sent).toEqual([{ device: { platform: "ios", env: "production", token: APNS_TOKEN }, push: push() }]);
    await handle(await signed(me.priv, "POST", `/v1/notifiers/${nid}/push`, push("route-2"), NOW), deps);
    expect(fcm.sent.map((s) => s.push.route)).toEqual(["route-2"]);
  });

  it("accepts no text: unknown fields are refused", async () => {
    const res = await handle(await signed(me.priv, "POST", `/v1/notifiers/${nid}/push`, { ...push(), body: "web-lead has a question" }, NOW), deps);
    expect(res.status).toBe(400);
    for (const bad of [{ ...push(), badge: -1 }, { ...push(), badge: 1.5 }, { ...push(), address: "-rf" }, { ...push(), address: "a b" }, { ...push(), route: "../x" }]) {
      expect((await handle(await signed(me.priv, "POST", `/v1/notifiers/${nid}/push`, bad, NOW), deps)).status).toBe(400);
    }
    expect(apns.sent.length + fcm.sent.length).toBe(0);
  });

  it("deletes the mapping when APNs or FCM says the token is gone", async () => {
    apns.next = { kind: "unregistered" };
    const res = await handle(await signed(me.priv, "POST", `/v1/notifiers/${nid}/push`, push(), NOW), deps);
    expect(res.status).toBe(410);
    expect(await res.json()).toEqual({ result: "unregistered" });
    expect(await store.getRoute(nid, "route-1")).toBeNull();
    const again = await handle(await signed(me.priv, "POST", `/v1/notifiers/${nid}/push`, push(), NOW), deps);
    expect(again.status).toBe(404);
    expect(await again.json()).toEqual({ result: "unknown_route" });
  });

  it("keeps the mapping on other failures", async () => {
    fcm.next = { kind: "failed", detail: "400 INVALID_ARGUMENT" };
    const res = await handle(await signed(me.priv, "POST", `/v1/notifiers/${nid}/push`, push("route-2"), NOW), deps);
    expect(res.status).toBe(502);
    expect(await store.getRoute(nid, "route-2")).not.toBeNull();
  });

  it("is rate limited per notifier", async () => {
    deps.notifierLimiter = new CountingLimiter(2);
    const statuses = [];
    for (let i = 0; i < 3; i++) statuses.push((await handle(await signed(me.priv, "POST", `/v1/notifiers/${nid}/push`, push(), NOW), deps)).status);
    expect(statuses).toEqual([200, 200, 429]);
  });

  it("refuses replays outside the window, tampered bodies and unknown notifiers", async () => {
    expect((await handle(await signed(me.priv, "POST", `/v1/notifiers/${nid}/push`, push(), NOW - 600), deps)).status).toBe(401);
    expect((await handle(await signed(me.priv, "POST", `/v1/notifiers/${nid}/push`, push(), NOW, { tamper: true }), deps)).status).toBe(401);
    const stranger = await ed25519();
    const sid = await notifierIdFor(b64urlDecode(stranger.pk)!);
    expect((await handle(await signed(stranger.priv, "POST", `/v1/notifiers/${sid}/push`, push(), NOW), deps)).status).toBe(401);
    expect(apns.sent.length).toBe(0);
  });

  it("refuses oversized bodies and unknown paths", async () => {
    const big = { ...push(), address: "t".repeat(5000) };
    expect((await handle(await signed(me.priv, "POST", `/v1/notifiers/${nid}/push`, big, NOW), deps)).status).toBe(413);
    expect((await handle(await signed(me.priv, "POST", `/v2/whatever`, {}, NOW), deps)).status).toBe(404);
  });
});
