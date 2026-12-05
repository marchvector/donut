# France: ANSSI declaration of supply of a cryptology means (draft)

**Decided (2026-12-05): file the declaration.** France stays **unticked** in App Store Connect
(Pricing and Availability) and Play Console (Countries / regions) until ANSSI's receipt
(récépissé) arrives. Nothing here has been filed.

ANSSI's website could not be read while this was written (its pages render in the browser
only), so every procedural detail below is from the texts and from memory and is marked
**verify**. Check each against ANSSI's current page on "contrôle réglementaire de la
cryptographie" (reached from https://cyber.gouv.fr → Réglementation → Cybersécurité des
produits) before filing.

## Why a declaration

- France regulates the **supply** (fourniture), import and export of cryptology means: Loi
  n° 2004-575 du 21 juin 2004 (LCEN), articles 29 to 40; Décret n° 2007-663 du 2 mai 2007; the
  forms and dossier contents are set by an arrêté (Arrêté du 29 janvier 2015, **verify** the
  current one).
- donut provides **confidentiality** (SSH and mosh encrypt the user's terminal and file
  traffic), not only authentication or integrity, so it is not covered by the "free" category
  (authentication / integrity only).
- Décret 2007-663, annex 1, lists categories exempt from formalities. Mass-market consumer
  software is **not** generally among them (**verify** the current annex; it was amended).
  Apple asks for the French declaration (or its approval) before an app with non-exempt
  encryption goes on the French storefront, which matches `ITSAppUsesNonExemptEncryption = YES`
  (`compliance/export-compliance.md`).
- One declaration covers the product as described; a later version that changes the
  cryptography (algorithms, key lengths) needs a new or amended declaration (**verify**).

## What to send

1. **The declaration form** for supply of a cryptology means (formulaire de déclaration de
   fourniture, annexed to the arrêté, **verify** its current number and download it from ANSSI's
   page). It identifies the declarant, the product, its version and its distribution.
2. **The technical dossier** (dossier technique). Draft content below.
3. Anything the form asks for about the declarant: legal entity, registration number, address,
   a named contact. See "TODO for the submitter".

### Technical annex (draft)

| Item | Answer |
|---|---|
| Product | donut - Terminal & Agents, iOS and Android apps, free, distributed through the App Store and Google Play |
| Purpose | SSH and mosh client for the user's own servers, with SFTP file access, local port forwarding, and a dashboard for coding agents running on those servers |
| Cryptographic functions | Confidentiality and integrity of the session between the phone and the user's own server; authentication of the server (pinned host key) and of the user (device key) |
| Who holds the keys | Only the user: session keys are negotiated per connection; the user key is generated on the phone and never leaves it; no key escrow, no master key, no developer access |
| SSH implementation | `russh` 0.65 (open source, Rust), client side, with its default algorithm lists (`core/donut-ssh`) |
| SSH key exchange | mlkem768x25519-sha256, curve25519-sha256 (and the pre-RFC 8731 name), diffie-hellman-group-exchange-sha256, diffie-hellman-group18-sha512, group17-sha512, group16-sha512, group15-sha512, group14-sha256 (2048 to 8192-bit DH); strict-kex extension |
| SSH ciphers | chacha20-poly1305@openssh.com (256-bit key), aes256-gcm@openssh.com, aes256-ctr, aes192-ctr, aes128-ctr |
| SSH MACs | hmac-sha2-512-etm, hmac-sha2-256-etm, hmac-sha2-512, hmac-sha2-256 (no SHA-1) |
| SSH host-key / signature algorithms accepted | Ed25519, ECDSA P-256 / P-384 / P-521, RSA with SHA-512 / SHA-256 (rsa-sha2), legacy ssh-rsa |
| User key | ECDSA P-256 generated in the iPhone's Secure Enclave (software key in the Keychain on devices without one) or the Android Keystore; signing only, never exported |
| mosh | AES-128 in OCB3 mode (128-bit key), the session key sent by `mosh-server` over the SSH channel; per-datagram authenticated encryption (`core/donut-mosh/src/crypto.rs`) |
| Push relay | The publisher's relay (`relay/`) is reached only by the user's own server over HTTPS (TLS by the platform), with Ed25519-signed requests; it carries no user content |
| Other | iOS / Android platform TLS for nothing else in the app (no developer endpoints are called by the app) |
| Changeability | Algorithms are fixed in the shipped binary; the user can't add or change them |
| Source availability | The client is open source (public repository); give its URL if the form asks |

Re-check this table against `Cargo.lock` (russh version) before filing; a russh upgrade can
change the default lists.

## TODO for the submitter

- **Legal entity** of the publisher (the App Store / Play developer account holder), its
  registration number and address. Not in this repo.
- **Contact** (name, role, email, phone) for ANSSI's questions. Not in this repo.
- Signature of the form by a person able to bind the entity (**verify** whether an electronic
  signature is accepted).
- Product version to declare (the first store build) and the expected date of supply.

## Where and how to submit (verify all)

- To ANSSI's office in charge of the regulatory control of cryptography (bureau contrôle
  réglementaire), by email or post as ANSSI's page says at filing time. Addresses that were
  used in the past: email to the address given on that page, post to ANSSI, 51 boulevard de
  La Tour-Maubourg, 75700 Paris 07 SP. **Verify both**; don't rely on these.
- Keep proof of sending and the exact dossier sent.

## Waiting period

- Under Décret 2007-663, ANSSI acknowledges a complete declaration with a receipt; it can ask for
  more information within a month, and the supply may start once the declaration is complete
  (in practice, once the receipt is issued). **Verify** the current wording and delay (it has
  been one month from receipt of a complete dossier).
- Until the receipt arrives: France stays unticked in both consoles. After it arrives: upload it
  where App Store Connect asks for French encryption documentation (Export Compliance), keep a
  copy, then tick France in both consoles.

## After filing

- Record the filing date, the receipt's reference and date here (no personal data).
- Re-file or amend if the cryptography changes (a new SSH library, new algorithms, a different
  mosh cipher).
