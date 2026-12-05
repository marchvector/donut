// The only notification the relay can send. Its text is fixed here; a notifier sends counts and
// ids, never words, so nothing from the user's screen or agent names passes through the relay.

export const TITLE = "donut";
export const BODY = "An agent needs you";

/** What a notifier may ask for. */
export interface PushRequest {
  route: string;
  /** How many agents are blocked right now (the badge). */
  badge: number;
  /** The hc terminal address (`t12` or `machine/t12`), so a tap opens that agent's chat. */
  address: string;
}

export const ROUTE_RE = /^[A-Za-z0-9_-]{1,64}$/;

/** Same rule as donut-hc's `is_address`. */
export function isAddress(a: string): boolean {
  return a.length > 0 && a.length <= 128 && /^[A-Za-z0-9/_.-]+$/.test(a) && !/^[-/.]/.test(a);
}

/** Strict parse: exactly these keys, nothing else (so no free text can ride along). */
export function parsePushRequest(v: unknown): PushRequest | string {
  if (!v || typeof v !== "object" || Array.isArray(v)) return "body must be a JSON object";
  const o = v as Record<string, unknown>;
  const extra = Object.keys(o).filter((k) => !["route", "badge", "address"].includes(k));
  if (extra.length) return `unknown field(s): ${extra.join(", ")}`;
  if (typeof o.route !== "string" || !ROUTE_RE.test(o.route)) return "bad route";
  if (typeof o.badge !== "number" || !Number.isInteger(o.badge) || o.badge < 0 || o.badge > 9999) return "bad badge";
  if (typeof o.address !== "string" || !isAddress(o.address)) return "bad address";
  return { route: o.route, badge: o.badge, address: o.address };
}

/** APNs payload; the app's tap handling (ios/Donut/Core/PushRoute.swift) reads `donut`. */
export function apnsPayload(p: PushRequest): unknown {
  return {
    aps: {
      alert: { title: TITLE, body: BODY },
      sound: "default",
      badge: p.badge,
      "thread-id": "donut-needs-you",
      "interruption-level": "time-sensitive",
    },
    donut: { route: p.route, address: p.address },
  };
}

/** FCM data message (all strings); the Android app draws the notification (Push.kt). */
export function fcmData(p: PushRequest): Record<string, string> {
  return { title: TITLE, body: BODY, badge: String(p.badge), route: p.route, address: p.address };
}
