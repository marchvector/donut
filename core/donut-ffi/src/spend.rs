//! Spend: herdr-teams token use (today and the last 7 local days) per company, team and agent,
//! read from `teams/spend.json` over SFTP and joined to the org in `teams.json`.

use donut_org::{SpendDoc, TeamsDoc, Window};

use crate::hub::{HcHub, TEAMS_JSON};
use crate::{on_runtime, DonutError};

/// herdr-teams writes its token ledger here (relative to the login directory).
pub(crate) const SPEND_JSON: &str = ".config/herdr-app/teams/spend.json";

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct SpendTotals {
    pub today: u64,
    pub week: u64,
    /// Agents with a spend record.
    pub counted: u32,
    /// Agents on another machine (their spend isn't in this host's ledger).
    pub remote: u32,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct SpendCompany {
    pub id: String,
    pub name: String,
    pub totals: SpendTotals,
}

/// A team in org pre-order. `subtree` covers it and everything below; `own` only its members.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct SpendTeam {
    pub id: String,
    pub company: Option<String>,
    pub parent: Option<String>,
    pub depth: u32,
    pub subtree: SpendTotals,
    pub own: SpendTotals,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct SpendAgent {
    pub id: String,
    pub name: String,
    pub team: String,
    pub today: u64,
    pub week: u64,
    /// It has a record in spend.json (false: no spend seen, shown as "—").
    pub known: bool,
    pub remote: bool,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct SpendSnapshot {
    /// When herdr-teams last wrote spend.json.
    pub at: Option<String>,
    /// spend.json exists on the host (false: herdr-teams hasn't recorded any spend yet).
    pub found: bool,
    pub total: SpendTotals,
    pub companies: Vec<SpendCompany>,
    pub teams: Vec<SpendTeam>,
    /// Live agents, highest week first.
    pub agents: Vec<SpendAgent>,
}

fn totals(t: donut_org::Tokens) -> SpendTotals {
    SpendTotals { today: t.today, week: t.week, counted: t.counted, remote: t.remote }
}

pub(crate) fn spend_snapshot(doc: &TeamsDoc, spend: &SpendDoc, w: &Window, found: bool) -> SpendSnapshot {
    let all: Vec<&str> = doc.roots().into_iter().flat_map(|r| doc.subtree_of(r)).collect();
    let companies = doc
        .companies()
        .into_iter()
        .map(|c| SpendCompany { totals: totals(doc.tokens(&doc.subtree_of(&c.root), spend, w)), id: c.id, name: c.name })
        .collect();
    let mut tops: Vec<String> = doc.companies().into_iter().map(|c| c.root).collect();
    tops.extend(doc.unassigned().into_iter().map(str::to_owned));
    let mut teams = Vec::new();
    for top in &tops {
        // One walk per tree, own tokens added up into the parents (see hub.rs org_snapshot).
        let walk = doc.walk(top);
        let company = doc.company_of_team(top);
        let own: Vec<donut_org::Tokens> = walk.iter().map(|(t, _)| doc.tokens(&[t], spend, w)).collect();
        let mut sub = own.clone();
        for i in (1..walk.len()).rev() {
            if let Some(p) = walk[i].1 {
                let s = sub[i];
                let to = &mut sub[p];
                to.today = to.today.saturating_add(s.today);
                to.week = to.week.saturating_add(s.week);
                to.counted += s.counted;
                to.remote += s.remote;
            }
        }
        let mut depth: Vec<u32> = Vec::with_capacity(walk.len());
        for (i, (t, parent)) in walk.iter().enumerate() {
            depth.push(parent.map_or(0, |p| depth[p] + 1));
            teams.push(SpendTeam {
                id: (*t).into(),
                company: company.clone(),
                parent: doc.team(t).and_then(|x| x.parent.clone()).filter(|p| doc.team(p).is_some()),
                depth: depth[i],
                subtree: totals(sub[i]),
                own: totals(own[i]),
            });
        }
    }
    let mut agents: Vec<SpendAgent> = doc
        .members
        .iter()
        .filter(|m| m.is_agent() && m.is_live() && m.team.as_deref().is_some_and(|t| doc.team(t).is_some()))
        .map(|m| {
            let remote = doc.is_remote(&m.id);
            let t = if remote { Default::default() } else { spend.member_tokens(&m.id, w) };
            SpendAgent { id: m.id.clone(), name: m.display_name().to_owned(), team: m.team.clone().unwrap(), today: t.today, week: t.week, known: t.known, remote }
        })
        .collect();
    agents.sort_by(|a, b| b.week.cmp(&a.week).then(b.today.cmp(&a.today)));
    SpendSnapshot { at: spend.at.clone(), found, total: totals(doc.tokens(&all, spend, w)), companies, teams, agents }
}

#[uniffi::export]
impl HcHub {
    /// Token spend per company, team and agent. `now_ms` and the device's UTC offset (minutes)
    /// decide which local days are "today" and "this week", as herdr-teams counts them.
    pub async fn spend(&self, now_ms: i64, utc_offset_minutes: i32) -> Result<SpendSnapshot, DonutError> {
        let session = self.session.clone();
        on_runtime(async move {
            let sftp = donut_sftp::Sftp::over_ssh(&session).await?;
            let bytes = sftp.read(TEAMS_JSON, 16 * 1024 * 1024).await.map_err(|_| DonutError::Network {
                message: "No herdr-teams org on this host (teams.json not found)".into(),
            })?;
            let doc = TeamsDoc::parse(&String::from_utf8_lossy(&bytes))
                .ok_or_else(|| DonutError::Network { message: "teams.json isn't in the expected shape".into() })?;
            // Only "no such file" means no spend yet; any other failure is reported.
            let (spend, found) = match sftp.read(SPEND_JSON, donut_org::MAX_SPEND_BYTES as u64).await {
                Ok(b) => {
                    let doc = SpendDoc::parse(&String::from_utf8_lossy(&b))
                        .ok_or_else(|| DonutError::Network { message: "spend.json isn't in the expected shape".into() })?;
                    (doc, true)
                }
                Err(_) if sftp.stat(SPEND_JSON).await.is_err() => (SpendDoc::default(), false),
                Err(e) => return Err(e.into()),
            };
            Ok(spend_snapshot(&doc, &spend, &Window::at(now_ms, utc_offset_minutes), found))
        })
        .await
    }
}

/// Compact token count for display: "950", "1.2k", "12k", "3.5M".
#[uniffi::export]
pub fn format_tokens(n: u64) -> String {
    donut_org::short_tokens(n as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!("{}/../donut-org/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn snapshot_rolls_up_fixture() {
        let doc = TeamsDoc::parse(&fixture("teams.json")).unwrap();
        let spend = SpendDoc::parse(&fixture("spend.json")).unwrap();
        let s = spend_snapshot(&doc, &spend, &Window::at(1_795_377_600_000, 0), true);
        assert_eq!(s.total, SpendTotals { today: 1_221_550, week: 1_222_150, counted: 2, remote: 2 });
        let acme = s.companies.iter().find(|c| c.id == "acme").unwrap();
        assert_eq!((acme.totals.today, acme.totals.week), (1_221_550, 1_222_150));
        let hq = s.teams.iter().find(|t| t.id == "acme-hq").unwrap();
        assert_eq!((hq.depth, hq.own.today, hq.subtree.today), (0, 21_500, 1_221_550));
        let web = s.teams.iter().find(|t| t.id == "acme-web").unwrap();
        assert_eq!((web.depth, web.own.week, web.parent.as_deref()), (2, 1_200_050, Some("acme-eng")));
        assert_eq!(s.agents.first().map(|a| a.id.as_str()), Some("m-w0"), "highest week first");
        let res = s.agents.iter().find(|a| a.id == "m-res").unwrap();
        assert!(res.remote && !res.known && res.week == 0, "remote agents aren't summed from this ledger");
        assert!(s.agents.iter().all(|a| a.id != "m-gone" && a.id != "st-db"), "laid off and stations left out");
        assert!(!s.agents.iter().find(|a| a.id == "m-vpe").unwrap().known);
    }

    #[test]
    fn missing_spend_is_all_zero() {
        let doc = TeamsDoc::parse(&fixture("teams.json")).unwrap();
        let s = spend_snapshot(&doc, &SpendDoc::default(), &Window::at(0, 0), false);
        assert!(!s.found && s.at.is_none());
        assert_eq!((s.total.today, s.total.week, s.total.counted), (0, 0, 0));
        assert!(s.agents.iter().all(|a| !a.known));
    }

    #[test]
    fn formats_tokens() {
        assert_eq!(format_tokens(0), "0");
        assert_eq!(format_tokens(1_200_050), "1.2M");
        assert_eq!(format_tokens(u64::MAX), "18446744073710M");
    }
}
