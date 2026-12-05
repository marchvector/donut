import { describe, expect, it } from "vitest";
import { b64urlDecode } from "../src/encoding";
import { BODY, TITLE } from "../src/payload";
import { Apns, Fcm, parseServiceAccount } from "../src/senders";
import { fakeFetch, jsonResponse, pkcs8Pem } from "./helpers";

const push = { route: "11111111-2222-3333-4444-555555555555", badge: 3, address: "t7" };
const ios = { platform: "ios" as const, env: "production", token: "abcdef0123" };
const android = { platform: "android" as const, env: "release", token: "dGVzdA:APA91bH-x_y" };

function decodePart(p: string) {
  return JSON.parse(new TextDecoder().decode(b64urlDecode(p)!));
}

async function apnsWith(responses: (() => Response)[], now = () => 1_800_000_000_000) {
  const { pem, pub } = await pkcs8Pem({ name: "ECDSA", namedCurve: "P-256" });
  const f = fakeFetch(responses);
  const a = new Apns({ keyPem: pem, keyId: "KEY123", teamId: "TEAM456", topic: "com.marchvector.donut" }, f.fn, now);
  return { a, f, pub };
}

describe("APNs", () => {
  it("signs an ES256 provider token and sends the fixed alert", async () => {
    const { a, f, pub } = await apnsWith([() => jsonResponse(200, null)]);
    expect(await a.send(ios, push)).toEqual({ kind: "sent" });
    const { url, init } = f.calls[0];
    expect(url).toBe("https://api.push.apple.com/3/device/abcdef0123");
    const h = init.headers as Record<string, string>;
    expect(h["apns-topic"]).toBe("com.marchvector.donut");
    expect(h["apns-push-type"]).toBe("alert");
    expect(h["apns-collapse-id"]).toBe("t7");
    const [hd, cl, sig] = h.authorization.replace("bearer ", "").split(".");
    expect(decodePart(hd)).toEqual({ alg: "ES256", kid: "KEY123" });
    expect(decodePart(cl)).toEqual({ iss: "TEAM456", iat: 1_800_000_000 });
    const ok = await crypto.subtle.verify({ name: "ECDSA", hash: "SHA-256" }, pub, b64urlDecode(sig)!, new TextEncoder().encode(`${hd}.${cl}`));
    expect(ok).toBe(true);
    const body = JSON.parse(init.body as string);
    expect(body.aps.alert).toEqual({ title: TITLE, body: BODY });
    expect(body.aps.badge).toBe(3);
    expect(body.donut).toEqual({ route: push.route, address: "t7" });
  });

  it("uses the sandbox host for sandbox tokens and caches the token", async () => {
    const { a, f } = await apnsWith([() => jsonResponse(200, null), () => jsonResponse(200, null)]);
    await a.send({ ...ios, env: "sandbox" }, push);
    await a.send(ios, push);
    expect(f.calls[0].url.startsWith("https://api.sandbox.push.apple.com/")).toBe(true);
    const auth = (i: number) => (f.calls[i].init.headers as Record<string, string>).authorization;
    expect(auth(0)).toBe(auth(1));
  });

  it("reports 410 as unregistered, keeps BadDeviceToken, retries an expired provider token once", async () => {
    const { a, f } = await apnsWith([
      () => jsonResponse(410, { reason: "Unregistered" }),
      () => jsonResponse(400, { reason: "BadDeviceToken" }),
      () => jsonResponse(403, { reason: "ExpiredProviderToken" }),
      () => jsonResponse(200, null),
    ]);
    expect(await a.send(ios, push)).toEqual({ kind: "unregistered" });
    expect((await a.send(ios, push)).kind).toBe("failed");
    expect(await a.send(ios, push)).toEqual({ kind: "sent" });
    expect(f.calls.length).toBe(4);
    expect(await a.send({ ...ios, token: "not-hex!" }, push)).toEqual({ kind: "unregistered" });
    expect(f.calls.length).toBe(4);
  });
});

async function fcmWith(responses: (() => Response)[]) {
  const { pem, pub } = await pkcs8Pem({ name: "RSASSA-PKCS1-v1_5", modulusLength: 2048, publicExponent: new Uint8Array([1, 0, 1]), hash: "SHA-256" });
  const sa = JSON.stringify({ project_id: "donut-test", client_email: "relay@donut-test.iam.gserviceaccount.com", private_key: pem, token_uri: "https://oauth2.example.test/token" });
  const f = fakeFetch(responses);
  return { c: new Fcm(sa, f.fn, () => 1_800_000_000_000), f, pub };
}

describe("FCM", () => {
  it("trades a signed assertion for an access token and sends a data-only message", async () => {
    const { c, f, pub } = await fcmWith([() => jsonResponse(200, { access_token: "ya29.test", expires_in: 3600 }), () => jsonResponse(200, { name: "x" })]);
    expect(await c.send(android, push)).toEqual({ kind: "sent" });
    expect(f.calls[0].url).toBe("https://oauth2.example.test/token");
    const assertion = new URLSearchParams(f.calls[0].init.body as string).get("assertion")!;
    const [hd, cl, sig] = assertion.split(".");
    expect(decodePart(cl)).toMatchObject({ iss: "relay@donut-test.iam.gserviceaccount.com", aud: "https://oauth2.example.test/token", scope: "https://www.googleapis.com/auth/firebase.messaging" });
    expect(await crypto.subtle.verify({ name: "RSASSA-PKCS1-v1_5" }, pub, b64urlDecode(sig)!, new TextEncoder().encode(`${hd}.${cl}`))).toBe(true);
    expect(f.calls[1].url).toBe("https://fcm.googleapis.com/v1/projects/donut-test/messages:send");
    expect((f.calls[1].init.headers as Record<string, string>).authorization).toBe("Bearer ya29.test");
    const msg = JSON.parse(f.calls[1].init.body as string).message;
    expect(msg.token).toBe(android.token);
    expect(msg.notification).toBeUndefined();
    expect(msg.data).toEqual({ title: TITLE, body: BODY, badge: "3", route: push.route, address: "t7" });
  });

  it("reports UNREGISTERED, keeps other errors, refreshes the access token once on 401", async () => {
    const unreg = { error: { status: "NOT_FOUND", details: [{ "@type": "type.googleapis.com/google.firebase.fcm.v1.FcmError", errorCode: "UNREGISTERED" }] } };
    const { c, f } = await fcmWith([
      () => jsonResponse(200, { access_token: "a1", expires_in: 3600 }),
      () => jsonResponse(404, unreg),
      () => jsonResponse(400, { error: { status: "INVALID_ARGUMENT" } }),
      () => jsonResponse(401, { error: { status: "UNAUTHENTICATED" } }),
      () => jsonResponse(200, { access_token: "a2", expires_in: 3600 }),
      () => jsonResponse(200, {}),
    ]);
    expect(await c.send(android, push)).toEqual({ kind: "unregistered" });
    expect(await c.send(android, push)).toEqual({ kind: "failed", detail: "400 INVALID_ARGUMENT" });
    expect(await c.send(android, push)).toEqual({ kind: "sent" });
    expect(f.calls.length).toBe(6);
    expect((await c.send({ ...android, token: "a b" }, push)).kind).toBe("failed");
  });

  it("refuses odd service accounts", () => {
    expect(() => parseServiceAccount("{}")).toThrow(/project_id/);
    const sa = (id: string, uri: string) => JSON.stringify({ project_id: id, client_email: "a@b", private_key: "x", token_uri: uri });
    expect(() => parseServiceAccount(sa("p/../x", "https://t"))).toThrow(/project_id/);
    expect(() => parseServiceAccount(sa("p", "http://evil.example/token"))).toThrow(/https/);
  });
});
