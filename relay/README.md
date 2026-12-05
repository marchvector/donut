# donut push relay

A Cloudflare Worker the **publisher** runs so store builds of donut get push without each user
needing an APNs key or a Firebase service account. Each host's `donut-notifier` (relay mode)
asks it to push; the relay holds the keys and forwards to APNs and FCM.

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

- **APNs needs HTTP/2.** The relay uses the Workers runtime's `fetch`. Whether Cloudflare's
  outbound fetch negotiates HTTP/2 with `api.push.apple.com` has not been checked here (**verify**
  with a real push from a deployed Worker to a TestFlight build; at least one APNs library ships a
  Workers variant, which suggests it works). If APNs refuses, the code uses only `fetch` and
  WebCrypto, so it can run unchanged behind a small Node, Deno or Bun server instead.
- FCM HTTP v1 works over HTTP/1.1.
- With `wrangler dev --remote`, point a notifier at the dev URL (`[relay] url`) and run
  `donut-notifier --test`.

## Develop and test

```sh
npm install
npm test           # vitest: signatures, the API with an in-memory store, APNs and FCM with a fake fetch
npm run typecheck  # tsc against @cloudflare/workers-types
```

Tests generate throwaway keys at run time; no real credentials are in this folder. `.gitignore`
keeps `.p8`, service-account JSON and `.dev.vars` out of git.
