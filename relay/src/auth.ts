// Request signing between a host's donut-notifier and the relay.
//
// At enrolment the notifier generates an Ed25519 key pair and keeps the private key on the host
// (~/.config/donut/relay.key). The relay stores only the public key; the notifier id is derived
// from it, so enrolment is idempotent and a leaked relay database can't forge requests.
//
// Every request carries:
//   donut-timestamp: unix seconds
//   donut-signature: base64url(Ed25519(signing string))
// signing string = "donut-relay-v1\n" + METHOD + "\n" + path + "\n" + timestamp + "\n" + hex(sha256(body))
// donut-notifier builds the same string (notifier/src/relay.rs); test/fixtures/signature-vector.json
// is checked by both test suites.

import { b64urlDecode, b64urlEncode, hex, sha256 } from "./encoding";

export const MAX_SKEW_SECONDS = 300;

export async function signingString(method: string, path: string, timestamp: string, body: Uint8Array): Promise<string> {
  return `donut-relay-v1\n${method.toUpperCase()}\n${path}\n${timestamp}\n${hex(await sha256(body))}`;
}

/** The notifier id for a raw 32-byte Ed25519 public key: the first 16 bytes of its SHA-256, hex. */
export async function notifierIdFor(publicKey: Uint8Array): Promise<string> {
  return hex((await sha256(publicKey)).slice(0, 16));
}

export function parsePublicKey(b64: unknown): Uint8Array | null {
  if (typeof b64 !== "string") return null;
  const pk = b64urlDecode(b64);
  return pk && pk.length === 32 ? pk : null;
}

export type AuthResult = { ok: true } | { ok: false; why: string };

/** Check one request's signature against `publicKey` (raw 32 bytes). `nowSeconds` is injectable for tests. */
export async function verifySignature(
  publicKey: Uint8Array,
  method: string,
  path: string,
  headers: Headers,
  body: Uint8Array,
  nowSeconds: number,
): Promise<AuthResult> {
  const ts = headers.get("donut-timestamp") ?? "";
  const sigText = headers.get("donut-signature") ?? "";
  if (!/^\d{1,12}$/.test(ts)) return { ok: false, why: "missing or bad donut-timestamp" };
  if (Math.abs(nowSeconds - Number(ts)) > MAX_SKEW_SECONDS) return { ok: false, why: "timestamp outside the allowed window" };
  const sig = b64urlDecode(sigText);
  if (!sig || sig.length !== 64) return { ok: false, why: "missing or bad donut-signature" };
  const key = await crypto.subtle.importKey("raw", publicKey, { name: "Ed25519" }, false, ["verify"]);
  const msg = new TextEncoder().encode(await signingString(method, path, ts, body));
  const good = await crypto.subtle.verify({ name: "Ed25519" }, key, sig, msg);
  return good ? { ok: true } : { ok: false, why: "signature does not verify" };
}

/** Test and tooling helper: sign like donut-notifier does. */
export async function signRequest(
  privateKey: CryptoKey,
  method: string,
  path: string,
  body: Uint8Array,
  nowSeconds: number,
): Promise<Record<string, string>> {
  const ts = String(nowSeconds);
  const msg = new TextEncoder().encode(await signingString(method, path, ts, body));
  const sig = await crypto.subtle.sign({ name: "Ed25519" }, privateKey, msg);
  return { "donut-timestamp": ts, "donut-signature": b64urlEncode(sig) };
}
