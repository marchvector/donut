# Age rating drafts

donut shows no content of its own. Everything on screen comes from servers the user runs: their
shell, their files and their own agents. Answers below follow from that. Question wording changes
between console versions; match each answer to the current form.

## App Store Connect (age rating questionnaire)

| Topic | Draft answer | Note |
|---|---|---|
| Violence (cartoon, realistic, graphic) | None | |
| Sexual content, nudity | None | |
| Profanity or crude humor | None | |
| Alcohol, tobacco, drugs | None | |
| Mature or suggestive themes | None | |
| Horror or fear themes | None | |
| Simulated gambling, contests | None | |
| Medical or treatment information | None | |
| Loot boxes, in-app purchases | No | No purchases in v1. |
| Messaging and chat with other people | No | The chat view shows the user's own agents on the user's own host, not other people. |
| User-generated content shared with others | No | Nothing is published or shared between users. |
| Advertising | No | |
| Parental controls / age assurance | No | |
| **Unrestricted web access** | **Yes** | Decided; see below. |

### Unrestricted web access: decided, **Yes** (2026-12-05)

- The port-forward screen opens `http://localhost:<port>` in `SFSafariViewController`
  (`ios/Donut/Forward/ForwardsScreen.swift`). The URL bar can't be edited, but links on the page
  can lead anywhere.
- A terminal can also reach any network service the user's host can.

Answered **Yes**, the safest reading: the app gets the higher age band that goes with it. That
suits a developer tool that holds keys with shell access.

## Google Play (IARC questionnaire)

Category to pick in the questionnaire: **Utility, Productivity, Communication, or Other**
(not Game, not Social).

| Question | Draft answer | Note |
|---|---|---|
| Violence, fear, sexuality, language, controlled substances, crude humor | No | |
| Gambling (real or simulated) | No | |
| Does the app let users interact or exchange content with other users? | No | Agents and hosts belong to the user. |
| Does the app share the user's current location with other users? | No | No location use at all. |
| Does the app allow purchases of digital goods? | No | |
| Is the app a web browser or search engine? | No | Port forwards open in the user's own browser (`ACTION_VIEW`); the app has no browser of its own. |
| Unrestricted internet access | **Yes** (if asked) | Same as Apple: a terminal reaches whatever the host reaches. IARC's form may not ask this directly. |

Expected result: low content bands; the unrestricted-access answer may raise them. Accept
whatever IARC assigns.

## Target audience (Play → App content → Target audience): decided, **18 and over only**

donut needs an SSH server and holds keys with shell access; it is not designed for children.
Only the 18+ age group is ticked, which keeps the app out of the Families policy requirements.
