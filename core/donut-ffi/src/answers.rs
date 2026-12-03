//! One-tap answers for blocked agents (issue #8): read the prompt off the agent's screen, show its
//! options as buttons, press the matching keys with hc `terminal.keys`. The parse lives in
//! `donut_hc::prompt` (fixture-tested); this is the FFI seam plus the re-check before sending.

use donut_hc::prompt::{self, Prompt};
use serde_json::json;

use crate::hub::HcHub;
use crate::DonutError;

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct PromptChoice {
    pub n: u8,
    pub label: String,
    pub detail: Option<String>,
    /// False: free text (or otherwise needs the terminal); show it greyed or not at all.
    pub answerable: bool,
    /// Grants a lasting permission ("always allow", "don't ask again", "auto mode"…): ask the
    /// user to confirm a second time and pass `confirmed_lasting: true`.
    pub lasting: bool,
}

/// What a blocked agent is asking. None from `read_prompt` means "unsure: open the terminal".
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct BlockedPrompt {
    /// permission or question.
    pub kind: String,
    pub title: Option<String>,
    pub question: String,
    pub body: Vec<String>,
    pub options: Vec<PromptChoice>,
    /// Pass back to `answer_prompt`; it refuses if the screen no longer shows this prompt.
    pub fingerprint: String,
}

pub(crate) fn record(p: &Prompt, turn: u64) -> BlockedPrompt {
    BlockedPrompt {
        kind: p.kind.name().into(),
        title: p.title.clone(),
        question: p.question.clone(),
        body: p.body.clone(),
        options: p
            .options
            .iter()
            .map(|o| PromptChoice { n: o.n, label: o.label.clone(), detail: o.detail.clone(), answerable: o.keys.is_some(), lasting: o.lasting })
            .collect(),
        fingerprint: p.fingerprint(turn),
    }
}

fn refused(r: prompt::Refusal) -> DonutError {
    DonutError::Network { message: r.to_string() }
}

impl HcHub {
    /// The agent's hc turn and status kind (`permission`, `question`, `auth`…) while it is
    /// blocked; None once it isn't (or is gone).
    fn blocked_turn(&self, address: &str) -> Option<(u64, Option<String>)> {
        self.table
            .lock()
            .unwrap()
            .terminals
            .get(address)
            .filter(|t| t.is_blocked())
            .map(|t| (t.turn, t.status.as_ref().and_then(|s| s.kind.clone())))
    }
}

#[uniffi::export]
impl HcHub {
    /// The prompt a blocked agent shows, parsed from its screen. None when it isn't blocked or the
    /// parse is unsure (show "Open terminal" instead).
    pub async fn read_prompt(&self, address: String) -> Result<Option<BlockedPrompt>, DonutError> {
        if !donut_hc::is_address(&address) {
            return Err(DonutError::Network { message: "bad terminal address".into() });
        }
        let Some(blocked) = self.blocked_turn(&address) else { return Ok(None) };
        let screen = self.read_screen(address.clone(), prompt::SCREEN_LINES).await?;
        if self.blocked_turn(&address).as_ref() != Some(&blocked) {
            return Ok(None);
        }
        let (turn, kind) = blocked;
        Ok(Prompt::parse_for(&screen, kind.as_deref()).map(|p| record(&p, turn)))
    }

    /// Answer option `n` of the prompt `fingerprint` names. Right before sending, the agent must
    /// still be blocked on the same turn and its screen must still show that exact prompt;
    /// lasting options need `confirmed_lasting`. Errors say why nothing was sent.
    pub async fn answer_prompt(&self, address: String, fingerprint: String, n: u8, confirmed_lasting: bool) -> Result<(), DonutError> {
        if !donut_hc::is_address(&address) {
            return Err(DonutError::Network { message: "bad terminal address".into() });
        }
        let blocked = self.blocked_turn(&address).ok_or(refused(prompt::Refusal::NoPrompt))?;
        let screen = self.read_screen(address.clone(), prompt::SCREEN_LINES).await?;
        if self.blocked_turn(&address).as_ref() != Some(&blocked) {
            return Err(refused(prompt::Refusal::Changed));
        }
        let (turn, kind) = blocked;
        let keys = prompt::plan_answer(&screen, kind.as_deref(), turn, &fingerprint, n, confirmed_lasting).map_err(refused)?;
        self.hc_request("terminal.keys", json!({"terminal": address, "keys": keys})).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn records_carry_what_the_buttons_need() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../donut-hc/tests/fixtures/prompts");
        let s = std::fs::read_to_string(format!("{dir}/permission-bash-mkdir.v2.1.321.recorded.txt")).unwrap();
        let p = donut_hc::prompt::Prompt::parse(&s).unwrap();
        let r = super::record(&p, 9);
        assert_eq!(r.kind, "permission");
        assert_eq!(r.fingerprint, p.fingerprint(9));
        assert_eq!(r.options.iter().map(|o| (o.n, o.answerable, o.lasting)).collect::<Vec<_>>(), [(1, true, false), (2, true, true), (3, true, true), (4, true, false)]);
        let q = std::fs::read_to_string(format!("{dir}/question-colour.handbuilt.txt")).unwrap();
        let r = super::record(&donut_hc::prompt::Prompt::parse(&q).unwrap(), 1);
        assert_eq!((r.kind.as_str(), r.options[2].answerable), ("question", false));
    }
}
