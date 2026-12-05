// Cloudflare Worker entry point for the donut push relay. See relay/README.md.

import { handle, type Limiter } from "./relay";
import { Apns, Fcm } from "./senders";
import { KvStore } from "./store";

export interface Env {
  TOKENS: KVNamespace;
  NOTIFIER_LIMITER?: Limiter;
  ENROLL_LIMITER?: Limiter;
  /** Secret: the APNs .p8 key (PKCS#8 PEM). */
  APNS_KEY?: string;
  APNS_KEY_ID?: string;
  APNS_TEAM_ID?: string;
  APNS_TOPIC?: string;
  /** Secret: the Firebase service-account JSON. */
  FCM_SERVICE_ACCOUNT?: string;
}

// One sender per isolate, so the APNs JWT and the Google access token are reused across requests.
let apns: Apns | null | undefined;
let fcm: Fcm | null | undefined;

function senders(env: Env) {
  if (apns === undefined) {
    apns =
      env.APNS_KEY && env.APNS_KEY_ID && env.APNS_TEAM_ID
        ? new Apns({ keyPem: env.APNS_KEY, keyId: env.APNS_KEY_ID, teamId: env.APNS_TEAM_ID, topic: env.APNS_TOPIC ?? "com.marchvector.donut" })
        : null;
  }
  if (fcm === undefined) fcm = env.FCM_SERVICE_ACCOUNT ? new Fcm(env.FCM_SERVICE_ACCOUNT) : null;
  return { apns, fcm };
}

export default {
  async fetch(req: Request, env: Env): Promise<Response> {
    try {
      return await handle(req, {
        store: new KvStore(env.TOKENS),
        ...senders(env),
        notifierLimiter: env.NOTIFIER_LIMITER,
        enrollLimiter: env.ENROLL_LIMITER,
        nowSeconds: () => Math.floor(Date.now() / 1000),
      });
    } catch {
      // No details: an exception message could carry a token.
      return new Response(JSON.stringify({ error: "internal error" }), { status: 500, headers: { "content-type": "application/json" } });
    }
  },
} satisfies ExportedHandler<Env>;
