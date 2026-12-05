import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { notifierIdFor, signingString, verifySignature } from "../src/auth";
import { b64urlDecode, b64urlEncode } from "../src/encoding";
import { ed25519 } from "./helpers";

const vector = JSON.parse(readFileSync(new URL("./fixtures/signature-vector.json", import.meta.url), "utf8"));

describe("request signatures", () => {
  it("matches the vector donut-notifier's tests also check", async () => {
    const seed = Uint8Array.from(vector.seed_hex.match(/../g).map((h: string) => parseInt(h, 16)));
    const pkcs8 = new Uint8Array([0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20, ...seed]);
    const key = await crypto.subtle.importKey("pkcs8", pkcs8, { name: "Ed25519" }, true, ["sign"]);
    const jwk = await crypto.subtle.exportKey("jwk", key);
    expect(jwk.x).toBe(vector.public_key);
    const pk = b64urlDecode(vector.public_key)!;
    expect(await notifierIdFor(pk)).toBe(vector.notifier_id);
    const body = new TextEncoder().encode(vector.body);
    expect(await signingString(vector.method, vector.path, vector.timestamp, body)).toBe(vector.signing_string);
    const sig = await crypto.subtle.sign({ name: "Ed25519" }, key, new TextEncoder().encode(vector.signing_string));
    expect(b64urlEncode(sig)).toBe(vector.signature);
    const headers = new Headers({ "donut-timestamp": vector.timestamp, "donut-signature": vector.signature });
    expect(await verifySignature(pk, "POST", vector.path, headers, body, 1700000100)).toEqual({ ok: true });
  });

  it("refuses stale, future, tampered and malformed requests", async () => {
    const pk = b64urlDecode(vector.public_key)!;
    const body = new TextEncoder().encode(vector.body);
    const h = (ts: string, sig = vector.signature) => new Headers({ "donut-timestamp": ts, "donut-signature": sig });
    expect((await verifySignature(pk, "POST", vector.path, h(vector.timestamp), body, 1700000000 + 301)).ok).toBe(false);
    expect((await verifySignature(pk, "POST", vector.path, h(vector.timestamp), body, 1700000000 - 301)).ok).toBe(false);
    const other = new TextEncoder().encode(vector.body.replace("2", "3"));
    expect((await verifySignature(pk, "POST", vector.path, h(vector.timestamp), other, 1700000000)).ok).toBe(false);
    expect((await verifySignature(pk, "PUT", vector.path, h(vector.timestamp), body, 1700000000)).ok).toBe(false);
    expect((await verifySignature(pk, "POST", vector.path, h("abc"), body, 1700000000)).ok).toBe(false);
    expect((await verifySignature(pk, "POST", vector.path, h(vector.timestamp, "nope"), body, 1700000000)).ok).toBe(false);
    const someoneElse = b64urlDecode((await ed25519()).pk)!;
    expect((await verifySignature(someoneElse, "POST", vector.path, h(vector.timestamp), body, 1700000000)).ok).toBe(false);
  });

  it("base64url decoding is strict", () => {
    expect(b64urlDecode("ab+c")).toBeNull();
    expect(b64urlDecode("a")).toBeNull();
    expect(Array.from(b64urlDecode("AQID")!)).toEqual([1, 2, 3]);
  });
});
