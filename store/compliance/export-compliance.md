# Export compliance (encryption)

**Status: needs the user's decision.** This page lists the facts and the questions; it does not
choose an answer. Encryption export rules are legal requirements. If unsure, ask someone qualified
before submitting.

## What encryption donut contains

donut implements encryption itself, in the Rust core, in addition to anything the OS provides.

| Where | What | Crate / API |
|---|---|---|
| SSH transport | Key exchange (curve25519 / ECDH), ciphers such as ChaCha20-Poly1305 and AES-GCM/CTR, host-key and user-key signatures | `russh` (`core/donut-ssh`) |
| mosh | AES-128-OCB3 datagram encryption, key from `mosh-server` over SSH | `aes`, `ocb3` (`core/donut-mosh/src/crypto.rs`) |
| SFTP | Runs inside the SSH channel | `russh-sftp` (`core/donut-sftp`) |
| User key | P-256 ECDSA in the Secure Enclave / Android Keystore (OS crypto, signing only) | CryptoKit, Android Keystore |
| Port forwards | Inside the SSH channel | `russh` |

All algorithms are standard and published (none proprietary). The encryption protects the
user's own data in transit to the user's own servers. It is the app's main purpose, not only
authentication.

## App Store Connect questions

Apple asks, per build (or once via `ITSAppUsesNonExemptEncryption` in Info.plist):

1. *Does your app use encryption?* Yes.
2. *Does it qualify for any of the exemptions?* Apple's listed exemptions include encryption
   used only for authentication, only within Apple's OS, or only to protect copyright. donut's
   SSH/mosh encryption is implemented in the app and protects data in transit, so the
   authentication-only and OS-only exemptions **appear not to apply**. Whether a
   mass-market classification is the right path is the decision below.
3. *Does your app implement standard encryption algorithms instead of, or in addition to, the
   OS's?* Yes (russh, aes/ocb3).
4. France: availability on the French storefront can require an encryption declaration with
   French authorities. Decide whether to ship there or file it.

`ITSAppUsesNonExemptEncryption` is **not set** in `ios/Donut/Info.plist` today, so App Store
Connect will ask on every upload. Setting it is part of the decision.

## US export classification (EAR), for the user to confirm

Facts that usually matter, not a ruling:
- Consumer apps with standard encryption are commonly classified as **mass market (5D992.c)**
  under License Exception ENC §740.17(b)(1).
- Since BIS's March 2021 rule, an annual **self-classification report** is generally no longer
  required for most mass-market items; it remains for some categories (for example components
  and toolkits). Confirm which applies to donut.
- donut's source is public. Publicly available encryption source code has its own treatment
  under the EAR (§734.3(b)(3), §742.15(b)); whether that covers the distributed store binary is
  for the user to confirm.
- Google Play has no export questionnaire, but the same US rules apply to distribution there.

## Decisions for the user

- [ ] Exempt or not, and the matching `ITSAppUsesNonExemptEncryption` value.
- [ ] Whether an annual self-classification report (or any BIS filing) is needed.
- [ ] Ship on the French storefront, and if so, file the declaration.
- [ ] Keep a short record of the classification (who decided, when, on what basis) outside this
      public repo.
