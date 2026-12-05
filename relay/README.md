# donut push relay

A small service the **publisher** runs (a Cloudflare Worker, or the same code as a Node server) so
store builds of donut get push without each user needing an APNs key or a Firebase service
account. Each host's `donut-notifier` (relay mode) asks it to push; the relay holds the keys and
forwards to APNs and FCM.

```
hc events ──► donut-notifier (user's host) ──signed──► relay (publisher) ──► APNs ──► iPhone
                 ▲ devices.json (app, over SFTP)                        └──► FCM ───► Android
```

## What it accepts, keeps and sends

| | |
|---|---|
| Accepts | Signed requests only (Ed25519, key made by the notifier at pairing). A push is exactly `{route, badge, address}`: a route id, a count, and an hc terminal address. Any other field is refused, so no text can ride along. |
| Keeps (KV) | Each notifier's **public key**, and **(notifier id, route id) → {platform, env, device token}**. Nothing else: no push contents, counts, IP addresses or timestamps. Workers Logs are off in `wrangler.toml`. |
| Sends | A fixed notification: title "donut", body "An agent needs you", the badge count, and `{route, address}` so a tap opens that agent's chat. |
| Deletes | A mapping when APNs answers 410 / `Unregistered` or FCM answers `UNREGISTERED`; a route when the notifier unregisters it (the phone left `devices.json`); everything for a notifier on `DELETE /v1/notifiers/:id`. |
| Limits | Per notifier (60 requests a minute) and per client IP for enrolment (10 a minute), via Workers Rate Limiting. Bodies over 4 KiB are refused. |

API and signing: `src/relay.ts` and `src/auth.ts` (header comments). The notifier's half is
`notifier/src/relay.rs`; `test/fixtures/signature-vector.json` pins the signing string for both.

Why the app never talks to the relay: the app already writes its push token to the user's host
over SFTP (`register_device`, `core/donut-ffi/src/hub.rs`) for direct mode, and the relay needs a
notifier key to accept a token anyway. Keeping the host as the only party that registers with the
relay meant no app change, no new network endpoint in the app, and a relay that only ever hears
from notifiers. More in `docs/PUSH.md`.

## Deploy (the publisher does this once)

Nothing here has been deployed. You need a Cloudflare account (the free Workers plan is enough to
start; check Rate Limiting and KV limits for your volume).

1. Install and sign in (from `relay/`):
   ```sh
   npm install
   npx wrangler login
   ```
2. Create the KV namespace and paste its id into `wrangler.toml` (`TODO_KV_NAMESPACE_ID`):
   ```sh
   npx wrangler kv namespace create TOKENS
   ```
3. APNs key: developer.apple.com → Certificates, IDs & Profiles → Keys → **+** → Apple Push
   Notifications service. Download `AuthKey_XXXXXXXXXX.p8` (once only). Put its key id in
   `wrangler.toml` (`APNS_KEY_ID`), check `APNS_TEAM_ID` and `APNS_TOPIC`, then:
   ```sh
   npx wrangler secret put APNS_KEY < AuthKey_XXXXXXXXXX.p8
   ```
4. Firebase: console → project settings → Service accounts → Generate new private key, then:
   ```sh
   npx wrangler secret put FCM_SERVICE_ACCOUNT < the-downloaded-file.json
   ```
   The Android app's `google-services.json` must come from the same Firebase project.
5. Pick unique `namespace_id`s for the two `[[ratelimits]]` if the account already uses 1001/1002.
6. Deploy, and note the URL (`https://donut-push-relay.<subdomain>.workers.dev`, or a custom
   domain):
   ```sh
   npx wrangler deploy
   ```
7. **Verify APNs end to end before relying on it** (see below), then put the URL where users find
   it: `docs/PUSH.md`'s `[relay] url`, and later a default in the notifier's install script.
8. Delete the `.p8` and service-account files from your disk once stored as secrets (keep the
   `.p8` backed up somewhere safe: Apple won't let you download it again).

Rotating a key: `npx wrangler secret put ...` again; the Worker picks it up on its next isolate.

## Verify before launch

- **APNs needs HTTP/2.** The Worker uses the Workers runtime's `fetch`; whether Cloudflare's
  outbound fetch negotiates HTTP/2 with `api.push.apple.com` has not been checked here
  (**verify** with a real push from a deployed Worker to a TestFlight build). If it doesn't, run
  the Node server below instead: it sends APNs over `node:http2`.
- FCM HTTP v1 works over HTTP/1.1.
- With `wrangler dev --remote`, point a notifier at the dev URL (`[relay] url`) and run
  `donut-notifier --test`.

## Worker or Node server

The request handling (`src/relay.ts`), signatures (`auth.ts`) and the APNs / FCM senders
(`senders.ts`) are shared. Only the edges differ:

| | Worker (`src/index.ts`) | Node server (`src/node/`) |
|---|---|---|
| Store | Cloudflare KV (`kv.ts`) | one JSON file, written atomically (`node/file-store.ts`) |
| APNs transport | the runtime's `fetch` (HTTP/2 unverified) | `node:http2`, one kept-open session per APNs host (`node/http2-fetch.ts`) |
| FCM transport | `fetch` | Node's `fetch` (HTTP/1.1 is fine for FCM) |
| Rate limits | Workers Rate Limiting | in memory, same limits (`node/server.ts`) |
| Client address | `cf-connecting-ip` | the socket's, or `X-Forwarded-For` with `RELAY_TRUST_PROXY=1` |
| TLS | Cloudflare's | a proxy in front (Caddy, nginx) |
| Runs on | Cloudflare, no server | any Linux box with Node 20+ (or Docker) |

Pick the **Worker** if a test push from a deployed Worker reaches a TestFlight build: nothing to
patch or keep up. Pick the **Node server** if APNs refuses the Worker's requests (no HTTP/2), or
to keep the relay off Cloudflare. Both speak the same API, so notifiers only need the URL.

### Node server

```sh
npm ci
npm run build:node            # dist/relay-node.mjs, one file, no dependencies at run time
RELAY_DATA=/var/lib/donut-relay/relay-store.json \
APNS_KEY_FILE=/etc/donut-relay/AuthKey.p8 APNS_KEY_ID=XXXXXXXXXX APNS_TEAM_ID=XXXXXXXXXX \
FCM_SERVICE_ACCOUNT_FILE=/etc/donut-relay/service-account.json \
node dist/relay-node.mjs      # http://127.0.0.1:8787
```

Configuration is all environment (`src/node/main.ts`): `RELAY_HOST` / `RELAY_PORT` (default
`127.0.0.1:8787`), `RELAY_DATA` (the store file), `RELAY_TRUST_PROXY=1` (only behind your own
proxy), `APNS_KEY_FILE`, `APNS_KEY_ID`, `APNS_TEAM_ID`, `APNS_TOPIC`, `FCM_SERVICE_ACCOUNT_FILE`.
Keys are read from files, never from variables. It listens on plain HTTP: put Caddy or nginx in
front for TLS (e.g. Caddy: `relay.example.org { reverse_proxy 127.0.0.1:8787 }`).

- **systemd:** `deploy/donut-relay.service` (a dynamic user, keys passed as credentials, the
  store in `/var/lib/donut-relay`, the usual sandboxing). Install steps are in its header.
- **Docker:** `deploy/Dockerfile` (`docker build -f deploy/Dockerfile -t donut-relay .` from
  `relay/`; the run line is in its header). Keep `/data` on a volume: it holds the token
  mappings.

Back up the store file if losing it matters: without it every notifier enrols again on its next
start and phones re-register on their next connect, so pushes pause until then.

## Develop and test

```sh
npm install
npm test           # vitest: signatures, the API with an in-memory store, APNs and FCM with a fake
                   # fetch; the Node path: APNs over a fake HTTP/2 session, the file store, limits,
                   # and the server end to end
npm run typecheck  # tsc twice: the Worker against @cloudflare/workers-types, src/node against Node
```

Tests generate throwaway keys at run time; no real credentials are in this folder. `.gitignore`
keeps `.p8`, service-account JSON and `.dev.vars` out of git.
