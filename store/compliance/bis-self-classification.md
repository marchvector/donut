# BIS annual self-classification report (draft)

**Status: draft, not sent.** The annual encryption self-classification report for donut, in the
format of Supplement No. 8 to Part 742 of the EAR. Background and the classification itself:
[`export-compliance.md`](export-compliance.md). Lines marked **verify** were not certain when this
was drafted.

## When and where

| | |
|---|---|
| Due | **February 1** each year, for items exported in the previous calendar year (January 1 to December 31). First report: February 1 after the year of donut's first store release. |
| Send to | `crypt-supp8@bis.doc.gov` (BIS) **and** `enc@nsa.gov` (ENC Encryption Request Coordinator), CSV attached (**verify** both against §740.17(e)(3) before sending) |
| Subject (suggested) | `Self-classification report for <calendar year>` (**verify** whether BIS asks for a set subject) |
| Format | Comma-separated values (`.csv`), one header row then one row per product, as below |
| Required? | Likely not, since BIS's March 2021 rule, for a finished mass-market consumer app; filed anyway by decision (**verify**) |

## The CSV

Column headers and order follow Supplement No. 8 to Part 742 (**verify** the current supplement:
BIS has revised it before). Fill every `TODO` from the publisher's records; keep the filled file
out of this public repo.

```csv
PRODUCT NAME,MODEL NUMBER,MANUFACTURER,ECCN,AUTHORIZATION TYPE,ITEM TYPE,SUBMITTER NAME,TELEPHONE NUMBER,E-MAIL ADDRESS,MAILING ADDRESS,NON-U.S. COMPONENTS,NON-U.S. MANUFACTURING LOCATIONS
donut - Terminal & Agents (iOS),TODO version shipped (e.g. 1.0),TODO publisher legal entity,5D992.c,MMKT,Mobile application,TODO submitter name,TODO phone,TODO email,TODO mailing address,NONE,NONE
donut - Terminal & Agents (Android),TODO version shipped (e.g. 0.1.0),TODO publisher legal entity,5D992.c,MMKT,Mobile application,TODO submitter name,TODO phone,TODO email,TODO mailing address,NONE,NONE
```

| Column | Value | Notes |
|---|---|---|
| PRODUCT NAME | `donut - Terminal & Agents` | One row per platform build; one row for both is likely fine if the versions match (**verify**) |
| MODEL NUMBER | The marketing version shipped that year | iOS `CFBundleShortVersionString` (`ios/project.yml` / Info.plist), Android `versionName` (`android/app/build.gradle.kts`) |
| MANUFACTURER | TODO: the publisher's legal entity | As on the store accounts |
| ECCN | `5D992.c` | Mass-market encryption software |
| AUTHORIZATION TYPE | `MMKT` | Mass market under §740.17(b)(1) (`ENC` is for §740.17(b)(2)/(b)(3) items) |
| ITEM TYPE | `Mobile application` | Supplement 8 lists suggested item types; pick the closest from the current list (**verify**; "Application software" may be the listed term) |
| SUBMITTER NAME, TELEPHONE NUMBER, E-MAIL ADDRESS, MAILING ADDRESS | TODO | The person filing for the publisher |
| NON-U.S. COMPONENTS | `NONE` | **verify**: the Rust crates (russh, RustCrypto `aes`/`ocb3`) are open source from many contributors; as publicly available source they are not usually "components" in this sense |
| NON-U.S. MANUFACTURING LOCATIONS | `NONE` | Built by the publisher; distributed by Apple and Google |

## Encryption details (for the record, not CSV columns)

Kept with the report in case BIS or Apple asks:

- **Function**: SSH client (with SFTP and port forwarding) and mosh client, to the user's own
  servers; encryption protects the user's data in transit.
- **Algorithms**: SSH key exchange curve25519-sha256 and ECDH; ciphers ChaCha20-Poly1305,
  AES-GCM, AES-CTR; MACs HMAC-SHA2; signatures Ed25519, ECDSA P-256, RSA (host keys). mosh:
  AES-128-OCB3. Exact sets: `russh`'s negotiated defaults in `core/donut-ssh`, and
  `core/donut-mosh/src/crypto.rs`.
- **Key lengths**: symmetric up to 256 bits; asymmetric curve25519 / P-256 (and RSA host keys as
  offered by the server).
- **Implementation**: open-source Rust libraries compiled into the app (`russh`, RustCrypto), plus
  OS key storage (Secure Enclave, Android Keystore) for the user's signing key.
- **User cannot change** the algorithms or key lengths beyond what the SSH server negotiates.
- **Push relay**: the publisher's push relay (if deployed) uses only HTTPS provided by its hosting
  platform; it is a service, not an exported item (**verify** that nothing needs listing for it).

## Checklist each January

1. Did a new donut version ship in the previous calendar year, or did its encryption change? If
   not, no report (**verify**).
2. Fill the CSV from the table above; check the column list against the current Supplement 8.
3. Email it to both addresses before February 1; keep the sent email and CSV outside this repo.
4. Note the date sent in the publisher's classification record.
