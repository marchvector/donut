//! Layouts over FFI: `HcHub.layouts()` lists built-in and user layouts (the user's come from hc
//! doc `donut.layouts`), `HcHub.render(id)` evaluates one against the live table. The app calls
//! `render` again on `HubObserver.on_agents_changed`, so views follow hub events. The engine
//! itself is `donut-layout`; this file only fetches the facts it needs (the doc, teams.json, git
//! roots) and maps the result to UniFFI records.

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::Mutex;

use donut_layout::{Card, Context, GroupBy, LayoutSpec, Style};
use serde_json::json;

use crate::hub::{HcHub, LineChannel};
use crate::{on_runtime, DonutError};

/// The hc doc users write their layouts to (`hc doc set donut.layouts …`).
pub(crate) const DOC_NAME: &str = "donut.layouts";

#[derive(uniffi::Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum LayoutStyle {
    List,
    Board,
    Grid,
    Focus,
}

#[derive(uniffi::Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum LayoutCard {
    Status,
    /// The last `tail_lines` screen lines: the renderer reads them with `read_screen`.
    Tail,
    /// The latest bubbles: the renderer reads them with `transcript` when `has_transcript`.
    Chat,
    Metrics,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct LayoutInfo {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub style: LayoutStyle,
    pub card: LayoutCard,
    /// `none`, `status`, `lane`, `label:<key>`, `machine`, `team` or `repo`.
    pub group_by: String,
    pub builtin: bool,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct LayoutCatalog {
    /// Built-ins first, then the user's.
    pub layouts: Vec<LayoutInfo>,
    /// Why the user doc was not loaded (refused, unreadable); the built-ins still work.
    pub problem: Option<String>,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct LayoutItem {
    pub address: String,
    pub name: String,
    /// idle, working, done, blocked, error … or finished/lost for a terminal that isn't live.
    pub state: String,
    pub terminal_state: String,
    pub blocked: bool,
    pub blocked_kind: Option<String>,
    pub message: Option<String>,
    pub cwd: Option<String>,
    /// Git branch of the cwd (or a short hash when detached); set by layouts grouped by repo.
    pub branch: Option<String>,
    /// hc machine of a remote terminal; None on this host.
    pub machine: Option<String>,
    pub turn: u64,
    pub status_ms: Option<u64>,
    pub is_agent: bool,
    pub has_transcript: bool,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct LayoutGroup {
    /// Stable id (`status:blocked`, `repo:/src/app`).
    pub key: String,
    pub title: String,
    pub items: Vec<LayoutItem>,
    /// Needs the user (blocked): draw it apart (the board's first column).
    pub attention: bool,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct LayoutView {
    pub id: String,
    pub name: String,
    pub style: LayoutStyle,
    pub card: LayoutCard,
    pub tail_lines: u32,
    pub groups: Vec<LayoutGroup>,
    /// Terminals that matched (the view carries at most 500).
    pub total: u32,
    pub truncated: bool,
    /// A fact the layout needed couldn't be read (no herdr-teams org …); grouping fell back.
    pub problem: Option<String>,
}

/// Per-hub layout state.
#[derive(Default)]
pub(crate) struct LayoutCache {
    user: Mutex<Option<Vec<LayoutSpec>>>,
    /// cwd → git root and branch (repos.rs).
    repos: crate::repos::RepoCache,
}

fn style(s: Style) -> LayoutStyle {
    match s {
        Style::List => LayoutStyle::List,
        Style::Board => LayoutStyle::Board,
        Style::Grid => LayoutStyle::Grid,
        Style::Focus => LayoutStyle::Focus,
    }
}

fn card(c: Card) -> LayoutCard {
    match c {
        Card::Status => LayoutCard::Status,
        Card::Tail => LayoutCard::Tail,
        Card::Chat => LayoutCard::Chat,
        Card::Metrics => LayoutCard::Metrics,
    }
}

fn info(s: &LayoutSpec, builtin: bool) -> LayoutInfo {
    LayoutInfo {
        id: s.id.clone(),
        name: s.name.clone(),
        description: s.description.clone(),
        style: style(s.style),
        card: card(s.card),
        group_by: s.group_by.as_wire(),
        builtin,
    }
}

pub(crate) fn catalog(user: &[LayoutSpec], problem: Option<String>) -> LayoutCatalog {
    let mut layouts: Vec<LayoutInfo> = donut_layout::builtins().iter().map(|s| info(s, true)).collect();
    layouts.extend(user.iter().map(|s| info(s, false)));
    LayoutCatalog { layouts, problem }
}

pub(crate) fn view_record(v: donut_layout::View, problem: Option<String>) -> LayoutView {
    LayoutView {
        id: v.id,
        name: v.name,
        style: style(v.style),
        card: card(v.card),
        tail_lines: v.tail_lines,
        total: v.total as u32,
        truncated: v.truncated,
        problem,
        groups: v
            .groups
            .into_iter()
            .map(|g| LayoutGroup {
                key: g.key,
                title: g.title,
                attention: g.attention,
                items: g
                    .items
                    .into_iter()
                    .map(|i| LayoutItem {
                        address: i.address,
                        name: i.name,
                        state: i.state,
                        terminal_state: i.terminal_state,
                        blocked: i.blocked,
                        blocked_kind: i.blocked_kind,
                        message: i.message,
                        cwd: i.cwd,
                        branch: i.branch,
                        machine: i.machine,
                        turn: i.turn,
                        status_ms: i.status_ms,
                        is_agent: i.is_agent,
                        has_transcript: i.has_transcript,
                    })
                    .collect(),
            })
            .collect(),
    }
}

/// The user layouts in a `doc.get` result (`{"value": …, "version": n}`).
pub(crate) fn user_from_doc_result(result: &serde_json::Value) -> Result<Vec<LayoutSpec>, String> {
    let value = result.get("value").unwrap_or(&serde_json::Value::Null);
    donut_layout::user_layouts(value).map_err(|e| format!("{DOC_NAME} refused: {e}"))
}

/// terminal address → team id, for the terminals of members on a team.
pub(crate) fn team_map(doc: &donut_org::TeamsDoc, terms: &[donut_hc::HcTerminal]) -> BTreeMap<String, String> {
    terms
        .iter()
        .filter_map(|t| {
            let m = doc.member_of_terminal(&t.address, terms)?;
            Some((t.address.clone(), doc.team_of(m)?.to_owned()))
        })
        .collect()
}

impl HcHub {
    /// One request on the shared requests channel (reopened if it died).
    pub(crate) async fn hc_request(&self, method: &'static str, params: serde_json::Value) -> Result<serde_json::Value, DonutError> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (session, requests) = (self.session.clone(), self.requests.clone());
        on_runtime(async move {
            let mut guard = requests.lock().await;
            LineChannel::drop_if_ended(&mut guard);
            if guard.is_none() {
                let mut ch = LineChannel::open(&session).await?;
                ch.call(1, "hello", json!({"generation": donut_hc::GENERATION})).await?;
                *guard = Some(ch);
            }
            let res = guard.as_mut().unwrap().call(id, method, params).await;
            if matches!(res, Err(DonutError::Closed)) {
                *guard = None;
            }
            res
        })
        .await
    }

    /// Fetch and parse the user doc, caching what parsed (nothing when it was refused).
    async fn load_user(&self) -> Option<String> {
        let (user, problem) = match self.hc_request("doc.get", json!({"name": DOC_NAME})).await {
            Ok(r) => match user_from_doc_result(&r) {
                Ok(u) => (u, None),
                Err(e) => (vec![], Some(e)),
            },
            Err(e) => (vec![], Some(format!("couldn't read {DOC_NAME}: {e}"))),
        };
        *self.layouts.user.lock().unwrap() = Some(user);
        problem
    }

    /// Git roots and branches for `cwds` (one exec for the ones not cached), cached per hub.
    async fn repo_context(&self, cwds: Vec<String>) -> Result<(BTreeMap<String, String>, BTreeMap<String, String>), DonutError> {
        let repos = &self.layouts.repos;
        let todo = repos.todo(&cwds, std::time::Instant::now());
        // While another render's lookup is running this one shows what's cached, not a second exec.
        if let Some(_lookup) = (!todo.is_empty()).then(|| repos.begin()).flatten() {
            let session = self.session.clone();
            let dirs = todo.clone();
            let r = on_runtime(async move { crate::repos::resolve(&session, &dirs).await }).await;
            let now = std::time::Instant::now();
            match r {
                Ok(r) => repos.store(&todo, r, now),
                Err(e) => {
                    repos.failed(&todo, now);
                    return Err(e);
                }
            }
        }
        Ok(repos.context(&cwds))
    }

    async fn team_context(&self, terms: Vec<donut_hc::HcTerminal>) -> Result<BTreeMap<String, String>, DonutError> {
        let session = self.session.clone();
        on_runtime(async move {
            let sftp = donut_sftp::Sftp::over_ssh(&session).await?;
            let bytes = sftp.read(crate::hub::TEAMS_JSON, 16 * 1024 * 1024).await.map_err(|_| DonutError::Network {
                message: "No herdr-teams org on this host (teams.json not found)".into(),
            })?;
            let doc = donut_org::TeamsDoc::parse(&String::from_utf8_lossy(&bytes))
                .ok_or_else(|| DonutError::Network { message: "teams.json isn't in the expected shape".into() })?;
            Ok(team_map(&doc, &terms))
        })
        .await
    }
}

#[uniffi::export]
impl HcHub {
    /// Built-in layouts and the user's (re-read from hc doc `donut.layouts` on every call).
    pub async fn layouts(&self) -> LayoutCatalog {
        let problem = self.load_user().await;
        let user = self.layouts.user.lock().unwrap().clone().unwrap_or_default();
        catalog(&user, problem)
    }

    /// Evaluate a layout against the live table. Call again on `on_agents_changed`.
    pub async fn render(&self, layout_id: String) -> Result<LayoutView, DonutError> {
        if !donut_layout::is_id(&layout_id) {
            return Err(DonutError::Network { message: "bad layout id".into() });
        }
        if self.layouts.user.lock().unwrap().is_none() && !donut_layout::is_builtin(&layout_id) {
            self.load_user().await;
        }
        let spec = {
            let user = self.layouts.user.lock().unwrap();
            donut_layout::find(&layout_id, user.as_deref().unwrap_or_default()).cloned()
        }
        .ok_or_else(|| DonutError::Network { message: format!("no layout {layout_id:?}") })?;
        let terms: Vec<donut_hc::HcTerminal> = self.table.lock().unwrap().terminals.values().cloned().collect();
        let mut ctx = Context::default();
        let mut problem = None;
        match spec.group_by {
            GroupBy::Repo => match self.repo_context(donut_layout::cwds(&spec, &terms)).await {
                Ok((repos, branches)) => (ctx.repos, ctx.branches) = (repos, branches),
                Err(e) => problem = Some(format!("couldn't find repositories: {e}")),
            },
            GroupBy::Team => match self.team_context(terms.clone()).await {
                Ok(t) => ctx.teams = t,
                Err(e) => problem = Some(e.to_string()),
            },
            _ => {}
        }
        Ok(view_record(donut_layout::evaluate(&spec, &terms, &ctx), problem))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn team_map_from_org_fixture() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../donut-org/tests/fixtures");
        let doc = donut_org::TeamsDoc::parse(&std::fs::read_to_string(format!("{dir}/teams.json")).unwrap()).unwrap();
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(format!("{dir}/terminals.json")).unwrap()).unwrap();
        let terms: Vec<_> = v.as_array().unwrap().iter().filter_map(donut_hc::HcTerminal::from_value).collect();
        let m = team_map(&doc, &terms);
        assert_eq!(m.get("t1").map(String::as_str), Some("acme-eng"), "m-vpe's labelled terminal");
        assert!(!m.contains_key("t6"), "a plain shell has no team");
        let spec = donut_layout::builtins().iter().find(|s| s.id == "teams").unwrap();
        let view = view_record(donut_layout::evaluate(spec, &terms, &Context { teams: m, ..Default::default() }), None);
        assert!(view.groups.iter().any(|g| g.title == "acme-eng" && g.items.iter().any(|i| i.address == "t1")));
        assert_eq!(view.style, LayoutStyle::List);
    }

    #[test]
    fn doc_results() {
        assert!(user_from_doc_result(&json!({"value": null, "version": 0})).unwrap().is_empty());
        let ok = json!({"value": {"version": 1, "layouts": [{"id": "mine", "name": "Mine", "group_by": "label:team.member"}]}, "version": 3});
        let user = user_from_doc_result(&ok).unwrap();
        let cat = catalog(&user, None);
        let mine = cat.layouts.iter().find(|l| l.id == "mine").unwrap();
        assert_eq!((mine.builtin, mine.group_by.as_str()), (false, "label:team.member"));
        assert!(cat.layouts.first().unwrap().builtin);
        let bad = json!({"value": {"version": 1, "layouts": [{"id": "x", "name": "X", "rm": "-rf"}]}});
        assert!(user_from_doc_result(&bad).unwrap_err().starts_with("donut.layouts refused: layouts[0]"));
    }
}
