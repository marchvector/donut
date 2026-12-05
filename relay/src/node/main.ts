// Starts the Node relay server (README.md, "Node server"). Configuration, all from the
// environment:
//   RELAY_HOST, RELAY_PORT        where to listen (default 127.0.0.1:8787; put a TLS proxy in front)
//   RELAY_DATA                    the store file (default ./relay-store.json; its folder must exist)
//   RELAY_TRUST_PROXY=1           take the client address from X-Forwarded-For (only behind your proxy)
//   APNS_KEY_FILE, APNS_KEY_ID, APNS_TEAM_ID, APNS_TOPIC   APNs token auth (the .p8 file's path)
//   FCM_SERVICE_ACCOUNT_FILE      the Firebase service-account JSON's path
// Keys are read from files, not variables, so they never show in `ps` or a unit file.

import { readFileSync } from "node:fs";
import { Apns, Fcm } from "../senders";
import { FileStore } from "./file-store";
import { http2Fetch } from "./http2-fetch";
import { createRelayServer, MemoryLimiter } from "./server";

const env = process.env;

async function main() {
  const store = await FileStore.open(env.RELAY_DATA ?? "relay-store.json");
  const apns =
    env.APNS_KEY_FILE && env.APNS_KEY_ID && env.APNS_TEAM_ID
      ? new Apns(
          { keyPem: readFileSync(env.APNS_KEY_FILE, "utf8"), keyId: env.APNS_KEY_ID, teamId: env.APNS_TEAM_ID, topic: env.APNS_TOPIC ?? "com.marchvector.donut" },
          http2Fetch(),
        )
      : null;
  // FCM HTTP v1 is fine over HTTP/1.1: Node's own fetch.
  const fcm = env.FCM_SERVICE_ACCOUNT_FILE ? new Fcm(readFileSync(env.FCM_SERVICE_ACCOUNT_FILE, "utf8")) : null;
  const server = createRelayServer(
    {
      store,
      apns,
      fcm,
      // The Worker's limits (wrangler.toml): 60 a minute per notifier, 10 enrolments a minute per address.
      notifierLimiter: new MemoryLimiter(60, 60_000),
      enrollLimiter: new MemoryLimiter(10, 60_000),
      nowSeconds: () => Math.floor(Date.now() / 1000),
    },
    { trustProxy: env.RELAY_TRUST_PROXY === "1" },
  );
  const host = env.RELAY_HOST ?? "127.0.0.1";
  const port = Number(env.RELAY_PORT ?? 8787);
  server.listen(port, host, () => {
    console.log(`donut push relay on http://${host}:${port} (apns ${apns ? "on" : "off"}, fcm ${fcm ? "on" : "off"})`);
  });
  const stop = () => server.close(() => process.exit(0));
  process.on("SIGTERM", stop);
  process.on("SIGINT", stop);
}

main().catch((e) => {
  console.error(`donut push relay: ${e instanceof Error ? e.message : String(e)}`);
  process.exit(1);
});
