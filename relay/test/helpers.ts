import { signRequest } from "../src/auth";
import { b64urlEncode } from "../src/encoding";

export async function ed25519(): Promise<{ priv: CryptoKey; pk: string }> {
  const kp = (await crypto.subtle.generateKey({ name: "Ed25519" }, true, ["sign", "verify"])) as CryptoKeyPair;
  const raw = (await crypto.subtle.exportKey("raw", kp.publicKey)) as ArrayBuffer;
  return { priv: kp.privateKey, pk: b64urlEncode(raw) };
}

export async function pkcs8Pem(alg: EcKeyGenParams | RsaHashedKeyGenParams): Promise<{ pem: string; pub: CryptoKey }> {
  const kp = (await crypto.subtle.generateKey(alg, true, ["sign", "verify"])) as CryptoKeyPair;
  const der = new Uint8Array((await crypto.subtle.exportKey("pkcs8", kp.privateKey)) as ArrayBuffer);
  let bin = "";
  for (const b of der) bin += String.fromCharCode(b);
  const b64 = btoa(bin).replace(/(.{64})/g, "$1\n");
  return { pem: `-----BEGIN PRIVATE KEY-----\n${b64}\n-----END PRIVATE KEY-----\n`, pub: kp.publicKey };
}

/** A signed request, as donut-notifier would send it. */
export async function signed(priv: CryptoKey, method: string, path: string, body: unknown, now: number, opts: { tamper?: boolean } = {}): Promise<Request> {
  const text = body === undefined ? "" : JSON.stringify(body);
  const bytes = new TextEncoder().encode(text);
  const headers = await signRequest(priv, method, path, bytes, now);
  const sent = opts.tamper ? text.replace("t1", "t2") : text;
  return new Request(`https://relay.test${path}`, {
    method,
    headers: { ...headers, "content-type": "application/json" },
    body: method === "GET" ? undefined : sent,
  });
}

/** A recording fetch: answers each call with the next canned response. */
export function fakeFetch(responses: (() => Response)[]) {
  const calls: { url: string; init: RequestInit }[] = [];
  const fn = (async (url: string | URL | Request, init?: RequestInit) => {
    calls.push({ url: String(url), init: init ?? {} });
    const next = responses.shift();
    if (!next) throw new Error("unexpected fetch");
    return next();
  }) as typeof fetch;
  return { fn, calls };
}

export function jsonResponse(status: number, body: unknown): Response {
  return new Response(body === null ? null : JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}
