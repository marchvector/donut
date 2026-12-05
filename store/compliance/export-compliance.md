# Export compliance (encryption)

**Status: decided.** donut declares **non-exempt encryption** and relies on the **mass-market**
classification: ECCN **5D992.c**, License Exception **ENC**, mass market (§740.17(b)(1) of the
EAR). `ITSAppUsesNonExemptEncryption = YES` is set in `ios/project.yml` (and so in the generated
`ios/Donut/Info.plist`). The annual self-classification report is drafted in
[`bis-self-classification.md`](bis-self-classification.md).

This is the publisher's own classification, not legal advice. Lines marked **verify** are ones the
drafter was not sure of; check them (or ask someone qualified) before the first submission.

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
user's own data in transit to the user's own servers; it is a main function of the app, not only
authentication, which is why the authentication-only exemption does not apply.

## Why mass market (5D992.c)

The §740.17(b)(1) / Category 5 Part 2 Note 3 criteria, as they apply here:

| Criterion | donut |
|---|---|
| Generally available to the public, sold from stock at retail (incl. app stores) | Yes: free on the App Store and Google Play to anyone |
| Cryptographic functionality cannot easily be changed by the user | Yes: fixed algorithms in the shipped binary |
| Installable by the user without substantial support from the supplier | Yes |
| Details available to the government on request | Yes (this page; the source is public) |
| Not a component, toolkit, library or chipset for others to build on | Yes: a finished consumer app (**verify** this keeps it out of the §740.17(b)(1) items that still need a report, see below) |

## App Store Connect answers

With `ITSAppUsesNonExemptEncryption = YES`, App Store Connect asks for export documentation once
per app rather than per build:

1. *Does your app use encryption?* **Yes.**
2. *Does it qualify for any exemption in Category 5 Part 2?* **No** (it implements SSH and mosh
   encryption itself).
3. *Does it implement standard algorithms instead of, or in addition to, the OS's?* **Yes**
   (russh, aes/ocb3).
4. *Mass market / ENC*: classified **5D992.c**, mass market under License Exception ENC. Apple may
   ask for the year-end self-classification report or a CCATS; the self-classification report is
   what applies to mass market (**verify** the current wording of the App Store Connect form; it
   changes).
5. **France**: decided, file the ANSSI declaration of supply; France stays unticked in both
   consoles until the receipt arrives. Draft and steps: `compliance/anssi-declaration.md`.

Google Play has no export questionnaire, but the same US rules cover distribution there; the same
classification applies to the Android build.

## The annual self-classification report

- **What**: one row per product, in the CSV format of Supplement No. 8 to Part 742. Draft:
  [`bis-self-classification.md`](bis-self-classification.md).
- **When**: by **February 1** each year, covering items first exported in the **previous calendar
  year** (January 1 to December 31). donut's first report is due February 1 of the year after its
  first store release. No report for a year in which nothing new (and no changed item) was
  exported (**verify**).
- **To**: email the CSV to BIS at `crypt-supp8@bis.doc.gov` and to the ENC Encryption Request
  Coordinator at `enc@nsa.gov` (**verify** both addresses against §740.17(e)(3) before sending).
- **Whether it is required**: BIS's March 2021 rule removed the self-classification report for
  most mass-market items, keeping it for some (for example components, chipsets, libraries and
  toolkits). A finished consumer app likely no longer needs it (**verify**). The decision is to
  file it anyway: it costs one email a year and leaves a record.

## Public source code

donut's source is public. Publicly available encryption source code has its own treatment under
the EAR (§734.3(b)(3), §742.15(b)); the distributed store binary is classified as above regardless.

## Keep outside this repo

A short record of the classification (who decided, when, on what basis, and each report as sent),
with the publisher's legal entity details. This repo is public.
