// APNs (token auth, ES256 JWT) and FCM HTTP v1 (service-account OAuth), with WebCrypto and fetch
// only, so the same code runs in a Worker or in Node. Credentials come from Worker secrets.

import { b64urlEncode, pemToDer } from "./encoding";
import type { Device } from "./store";
import { apnsPayload, fcmData, type PushRequest } from "./payload";

export type Outcome = { kind: "sent" } | { kind: "unregistered" } | { kind: "failed"; detail: string };

export interface Sender {
  send(device: Device, push: PushRequest): Promise<Outcome>;
}

type Fetch = typeof fetch;
type Clock = () => number; // milliseconds

function jwtPart(v: unknown): string {
  return b64urlEncode(new TextEncoder().encode(JSON.stringify(v)));
}

function short(s: unknown): string {
  return String(s ?? "").replace(/[\u0000-\u001f]/g, "").slice(0, 120);
}

export const APNS_TOKEN_RE = /^[0-9a-fA-F]{1,200}$/;
export const FCM_TOKEN_RE = /^[A-Za-z0-9_:-]{1,1024}$/;

export interface ApnsConfig {
  keyPem: string;
  keyId: string;
  teamId: string;
  topic: string;
  sandboxBase?: string;
  productionBase?: string;
}

export class Apns implements Sender {
  private key: Promise<CryptoKey>;
  private jwt: { token: string; at: number } | null = null;
  private sandboxBase: string;
  private productionBase: string;

  constructor(private cfg: ApnsConfig, private fetchFn: Fetch = fetch, private now: Clock = Date.now) {
    this.key = crypto.subtle.importKey("pkcs8", pemToDer(cfg.keyPem), { name: "ECDSA", namedCurve: "P-256" }, false, ["sign"]);
    this.sandboxBase = cfg.sandboxBase ?? "https://api.sandbox.push.apple.com";
    this.productionBase = cfg.productionBase ?? "https://api.push.apple.com";
  }

  /** Provider token; Apple wants it refreshed between 20 and 60 minutes. */
  async token(): Promise<string> {
    if (this.jwt && this.now() - this.jwt.at < 40 * 60 * 1000) return this.jwt.token;
    const iat = Math.floor(this.now() / 1000);
    const input = `${jwtPart({ alg: "ES256", kid: this.cfg.keyId })}.${jwtPart({ iss: this.cfg.teamId, iat })}`;
    // WebCrypto's ECDSA signature is already the raw r||s that JWS wants.
    const sig = await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, await this.key, new TextEncoder().encode(input));
    this.jwt = { token: `${input}.${b64urlEncode(sig)}`, at: this.now() };
    return this.jwt.token;
  }

  async send(device: Device, push: PushRequest): Promise<Outcome> {
    if (!APNS_TOKEN_RE.test(device.token)) return { kind: "unregistered" };
    for (let attempt = 0; attempt < 2; attempt++) {
      const base = device.env === "production" ? this.productionBase : this.sandboxBase;
      let res: Response;
      try {
        res = await this.fetchFn(`${base}/3/device/${device.token}`, {
          method: "POST",
          headers: {
            authorization: `bearer ${await this.token()}`,
            "apns-topic": this.cfg.topic,
            "apns-push-type": "alert",
            "apns-priority": "10",
            "apns-collapse-id": push.address.slice(0, 64),
            "content-type": "application/json",
          },
          body: JSON.stringify(apnsPayload(push)),
        });
      } catch (e) {
        return { kind: "failed", detail: short(e) };
      }
      if (res.ok) return { kind: "sent" };
      const reason = await res
        .json()
        .then((v) => (v as { reason?: string }).reason ?? "")
        .catch(() => "");
      // Only Apple saying the token is gone removes it. BadDeviceToken is usually the wrong
      // environment (a routing problem), not a dead phone.
      if (res.status === 410 || reason === "Unregistered") return { kind: "unregistered" };
      if (res.status === 403 && attempt === 0 && (reason === "ExpiredProviderToken" || reason === "InvalidProviderToken")) {
        this.jwt = null;
        continue;
      }
      return { kind: "failed", detail: `${res.status} ${short(reason)}` };
    }
    return { kind: "failed", detail: "provider token refused twice" };
  }
}

interface ServiceAccount {
  project_id: string;
  client_email: string;
  private_key: string;
  token_uri: string;
}

export function parseServiceAccount(json: string): ServiceAccount {
  const v = JSON.parse(json) as Partial<ServiceAccount>;
  for (const k of ["project_id", "client_email", "private_key"] as const) {
    if (typeof v[k] !== "string" || !v[k]) throw new Error(`service account: no ${k}`);
  }
  if (!/^[A-Za-z0-9-]{1,64}$/.test(v.project_id!)) throw new Error("service account: project_id isn't a Firebase project id");
  const token_uri = v.token_uri ?? "https://oauth2.googleapis.com/token";
  if (!token_uri.startsWith("https://")) throw new Error("service account: token_uri must be https");
  return { project_id: v.project_id!, client_email: v.client_email!, private_key: v.private_key!, token_uri };
}

const FCM_SCOPE = "https://www.googleapis.com/auth/firebase.messaging";

export class Fcm implements Sender {
  private sa: ServiceAccount;
  private key: Promise<CryptoKey>;
  private access: { token: string; until: number } | null = null;

  constructor(serviceAccountJson: string, private fetchFn: Fetch = fetch, private now: Clock = Date.now, private apiBase = "https://fcm.googleapis.com") {
    this.sa = parseServiceAccount(serviceAccountJson);
    this.key = crypto.subtle.importKey("pkcs8", pemToDer(this.sa.private_key), { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" }, false, ["sign"]);
  }

  /** OAuth access token (RFC 7523 JWT bearer grant), cached until a minute before it expires. */
  async accessToken(): Promise<string> {
    if (this.access && this.now() < this.access.until) return this.access.token;
    const iat = Math.floor(this.now() / 1000);
    const input = `${jwtPart({ alg: "RS256", typ: "JWT" })}.${jwtPart({ iss: this.sa.client_email, scope: FCM_SCOPE, aud: this.sa.token_uri, iat, exp: iat + 3600 })}`;
    const sig = await crypto.subtle.sign({ name: "RSASSA-PKCS1-v1_5" }, await this.key, new TextEncoder().encode(input));
    const res = await this.fetchFn(this.sa.token_uri, {
      method: "POST",
      headers: { "content-type": "application/x-www-form-urlencoded" },
      body: `grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer&assertion=${input}.${b64urlEncode(sig)}`,
    });
    const v = (await res.json().catch(() => ({}))) as { access_token?: string; expires_in?: number; error?: string };
    if (!res.ok || !v.access_token) throw new Error(`token: ${res.status} ${short(v.error)}`);
    const life = Math.min(Math.max(v.expires_in ?? 3600, 60), 3600);
    this.access = { token: v.access_token, until: this.now() + (life - 60) * 1000 };
    return v.access_token;
  }

  async send(device: Device, push: PushRequest): Promise<Outcome> {
    // Never sent and never pruned: only FCM saying UNREGISTERED removes a device.
    if (!FCM_TOKEN_RE.test(device.token)) return { kind: "failed", detail: "not an FCM registration token" };
    for (let attempt = 0; attempt < 2; attempt++) {
      let res: Response;
      try {
        const access = await this.accessToken();
        res = await this.fetchFn(`${this.apiBase}/v1/projects/${this.sa.project_id}/messages:send`, {
          method: "POST",
          headers: { authorization: `Bearer ${access}`, "content-type": "application/json" },
          body: JSON.stringify({
            message: {
              token: device.token,
              data: fcmData(push),
              android: { priority: "HIGH", collapse_key: push.address.slice(0, 64), ttl: "3600s" },
            },
          }),
        });
      } catch (e) {
        return { kind: "failed", detail: short(e instanceof Error ? e.message : e) };
      }
      if (res.ok) return { kind: "sent" };
      const v = (await res.json().catch(() => ({}))) as { error?: { status?: string; details?: { errorCode?: string }[] } };
      const code = v.error?.details?.find((d) => d.errorCode)?.errorCode ?? v.error?.status ?? "";
      if (code === "UNREGISTERED") return { kind: "unregistered" };
      if (res.status === 401 && attempt === 0) {
        this.access = null;
        continue;
      }
      return { kind: "failed", detail: `${res.status} ${short(code)}` };
    }
    return { kind: "failed", detail: "access token refused twice" };
  }
}
