# App Store categories

**Decided (2026-12-05):** Developer Tools primary, Productivity secondary.

| | Decision | Why |
|---|---|---|
| Primary | **Developer Tools** | donut is an SSH/mosh terminal, an SFTP file browser and a port forwarder, and its dashboard watches coding agents. The people searching for it browse Developer Tools, next to other SSH clients. |
| Secondary | **Productivity** | The agent side (Needs you, one-tap answers, push when blocked, Focus) is about acting on work quickly from the phone. |

Considered and not suggested: **Utilities** (a broader shelf where a terminal competes with
calculators and flashlights) and **Business** (implies an enterprise product with accounts,
which donut does not have).

The primary category also sets which age-rating defaults App Store Connect suggests; it does not
change the questionnaire answers in `store/compliance/age-rating.md`.

Fastlane deliver equivalents: `primary_category: DEVELOPER_TOOLS`,
`secondary_category: PRODUCTIVITY` (set in a Deliverfile, not as files here).
