use super::*;
use crate::doc::parse;
use serde_json::{json, Value};

fn term(v: Value) -> HcTerminal {
    HcTerminal::from_value(&v).unwrap()
}

fn agent(address: &str, state: &str, ms: u64) -> Value {
    json!({"address": address, "state": "live", "status": {"state": state, "app": "claude"}, "status_ms": ms,
           "created_ms": 1000, "foreground": {"argv": ["claude"]}, "labels": {}})
}

fn leaf(id: &str, t: &str) -> Value {
    json!({"type": "block", "id": id, "content": {"terminal": t}})
}

struct Fixture {
    docs: Vec<Doc>,
    terminals: BTreeMap<String, HcTerminal>,
    git: BTreeMap<(String, String), GitInfo>,
    nest: BTreeMap<String, NestFile>,
}

impl Fixture {
    fn new() -> Fixture {
        let host = json!({"spaces": [
            {"id": "sp-api", "name": "api", "folder": "/src/api", "tabs": [
                {"id": "tb-server", "name": "server", "root": {"type": "row", "id": "r1", "children": [
                    leaf("p1", "t1"),
                    {"type": "column", "id": "c1", "children": [leaf("p2", "t2"), leaf("p3", "t3")]}]}},
                {"id": "tb-tests", "root": leaf("p4", "t4")}]},
            {"id": "sp-web", "name": "web", "folder": "/src/web", "tabs": [{"id": "tb-web", "root": leaf("p5", "t5")}]},
            {"id": "sp-docs", "folder": "/src/docs", "tabs": [{"id": "tb-docs", "root": leaf("p6", "t6")}]}]});
        let lab = json!({"spaces": [{"id": "sp-gpu", "name": "gpu", "tabs": [{"id": "tb-gpu", "root": leaf("p1", "t1")}]}]});
        let mut t: Vec<Value> = vec![
            agent("t1", "working", 5000),
            json!({"address": "t2", "state": "live", "cwd": "/src/api", "title": "zsh", "foreground": {"argv": ["zsh"]}}),
            agent("t3", "blocked", 4000),
            agent("t4", "idle", 3000),
            agent("t5", "done", 6000),
            json!({"address": "t6", "state": "live", "cwd": "/src/docs/book", "foreground": {"argv": ["zsh"]}}),
            agent("t7", "working", 7000),
            json!({"address": "t8", "state": "live", "parent": "t7", "name": "test-run", "foreground": {"argv": ["cargo"]}}),
            agent("t9", "working", 2000),
            agent("lab/t1", "working", 1000),
            json!({"address": "t10", "state": "finished", "foreground": null}),
        ];
        t[0]["cwd"] = json!("/src/api/server");
        t[0]["title"] = json!("✳ Fix the login page");
        t[2]["status"]["kind"] = json!("permission");
        t[3]["labels"] = json!({"nest.parent": "t3@1000"});
        t[4]["labels"] = json!({"herdr.pinned": "1"});
        t[6]["parent"] = json!("t1");
        t[6]["name"] = json!("reviewer");
        t[8]["labels"] = json!({"herdr.space": "sp-api", "herdr.tab": "tb-new"});
        let terminals = t.into_iter().map(term).map(|t| (t.address.clone(), t)).collect();
        let git = BTreeMap::from([(
            (String::new(), "/src/api/server".to_owned()),
            GitInfo { repo: "acme".into(), branch: Some("spike".into()), ahead: 2, behind: 1, linked: false },
        )]);
        let nest = BTreeMap::from([(String::new(), NestFile { spaces: BTreeMap::from([("sp-docs".into(), "sp-web".into())]), represent: BTreeMap::new() })]);
        Fixture { docs: vec![parse(&host, None).unwrap(), parse(&lab, Some("lab")).unwrap()], terminals, git, nest }
    }

    fn world(&self) -> World<'_> {
        World { docs: &self.docs, terminals: &self.terminals, git: &self.git, nest: &self.nest, core_id: "c0ffee" }
    }

    fn view(&self, settings: Settings, prefs: &mut Prefs) -> View {
        build(&self.world(), settings, prefs, true).0
    }
}

fn titles(v: &View) -> Vec<(String, String)> {
    v.agents.groups.iter().flat_map(|g| g.entries.iter().map(move |e| (g.id.clone(), format!("{}{}", "  ".repeat(e.depth as usize), e.address)))).collect()
}

#[test]
fn spaces_tabs_and_panes_join_terminals() {
    let f = Fixture::new();
    let v = f.view(Settings::default(), &mut Prefs::default());
    let names: Vec<(&str, u32)> = v.spaces.iter().map(|s| (s.name.as_str(), s.depth)).collect();
    assert_eq!(names, [("api", 0), ("web", 0), ("docs", 1), ("gpu", 0)], "docs nests under web (~/.herdr-nest.json)");
    let api = &v.spaces[0];
    assert_eq!(api.status, Some(Status::Blocked), "t3 needs you");
    assert_eq!((api.git_tail.as_deref(), api.git.as_ref().unwrap().ahead), (Some("acme · spike"), 2));
    assert_eq!(api.color.as_deref(), Some("cyan"));
    let labels: Vec<&str> = api.tabs.iter().map(|t| t.label.as_str()).collect();
    assert_eq!(labels, ["server", "claude", "claude"], "unnamed tabs: their agent's telling title, else the program");
    assert!(api.tabs[2].pending, "t9's tab isn't in the doc yet");
    assert_eq!(api.tabs[2].id, "tb-new");
    let server = &api.tabs[0];
    assert_eq!((server.panes.len(), server.panes_listed, server.status), (3, true, Some(Status::Blocked)));
    assert_eq!(server.panes[0].label, "Fix the login page", "status glyph dropped");
    assert_eq!(server.panes[1].label, "zsh");
    assert_eq!((server.panes[1].folder.as_deref(), server.panes[1].is_agent), (Some("api"), false));
    assert_eq!(v.spaces[3].tabs[0].panes[0].terminal.as_deref(), Some("lab/t1"), "a remote doc's terminal");
    assert_eq!(v.spaces[3].machine.as_deref(), Some("lab"));
    let docs = &v.spaces[2];
    assert_eq!((docs.name.as_str(), docs.letter.as_str()), ("docs", "D"), "an unnamed space: its folder");
}

#[test]
fn tab_lists_follow_space_tabs() {
    let f = Fixture::new();
    let mut prefs = Prefs::default();
    let s = |mode: &str| Settings::from_values(mode, "true", "priority", "show");
    assert!(!f.view(s("click"), &mut prefs).spaces[0].tabs_listed, "click: closed until tapped");
    prefs.toggle_tabs("sp-api");
    assert!(f.view(s("click"), &mut prefs).spaces[0].tabs_listed);
    let always = f.view(s("always"), &mut prefs);
    assert!(always.spaces[0].tabs_listed && !always.spaces[1].tabs_listed, "always: only spaces with several tabs");
    assert!(!f.view(s("off"), &mut prefs).spaces[0].tabs_listed);
    let no_split = f.view(Settings::from_values("always", "false", "priority", "show"), &mut prefs);
    assert!(!no_split.spaces[0].tabs[0].panes_listed, "split_panes off");
}

#[test]
fn agents_by_priority_with_helpers_and_nesting() {
    let f = Fixture::new();
    let v = f.view(Settings::default(), &mut Prefs::default());
    assert_eq!((v.agents.agents, v.agents.need_you), (5, 1), "t4 is nested, t7 is a helper");
    let got = titles(&v);
    let want: Vec<(&str, &str)> = vec![
        ("pinned", "t5"),
        ("status:blocked", "t3"),
        ("status:blocked", "  t4"),
        ("status:working", "t1"),
        ("status:working", "  t7"),
        ("status:working", "    t8"),
        ("status:working", "t9"),
        ("status:working", "lab/t1"),
    ];
    assert_eq!(got, want.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>());
    let g = &v.agents.groups;
    assert_eq!(g.iter().map(|g| g.title.as_str()).collect::<Vec<_>>(), ["Pinned", "Needs you", "Working"]);
    let t1 = &g[2].entries[0];
    assert_eq!((t1.title.as_str(), t1.detail.as_deref()), ("api", Some("server")));
    assert_eq!((t1.helper_count, t1.helper_status, t1.pane_id.as_deref()), (2, Some(Status::Working), Some("p1")));
    let t8 = &g[2].entries[2];
    assert_eq!((t8.kind, t8.title.as_str(), t8.status, t8.is_agent), (EntryKind::Helper, "test-run", Status::Idle, false));
    let remote = g[2].entries.last().unwrap();
    assert_eq!((remote.machine.as_deref(), remote.title.as_str()), (Some("lab"), "gpu"));
    let t3 = &g[1].entries[0];
    assert_eq!((t3.status, t3.shown, t3.helper_count), (Status::Blocked, Status::Blocked, 1));
    let t4 = &g[1].entries[1];
    assert_eq!(t4.kind, EntryKind::Nested);
}

#[test]
fn helpers_roll_up_and_fold() {
    let mut f = Fixture::new();
    let folded = Settings::from_values("click", "true", "priority", "folded");
    let mut prefs = Prefs::default();
    let v = f.view(folded, &mut prefs);
    let t1 = v.agents.groups[2].entries.iter().find(|e| e.address == "t1").unwrap();
    assert!(t1.folded, "helpers: folded");
    assert!(!titles(&v).iter().any(|(_, a)| a.trim() == "t7"), "folded helpers aren't listed");
    // The person's own choice wins over the setting.
    prefs.set_fold("t1", false);
    let v = f.view(folded, &mut prefs);
    assert!(titles(&v).iter().any(|(_, a)| a.trim() == "t8"));
    // A helper that needs you can't be folded, and lifts its agent into Needs you.
    prefs.set_fold("t1", true);
    f.terminals.insert("t7".into(), term(agent("t7", "blocked", 9000)).with_parent("t1"));
    let v = f.view(folded, &mut prefs);
    let t1 = v.agents.groups.iter().flat_map(|g| &g.entries).find(|e| e.address == "t1").unwrap();
    assert_eq!((t1.status, t1.shown, t1.forced, t1.folded), (Status::Working, Status::Blocked, true, false));
    assert_eq!(v.agents.need_you, 2);
    assert_eq!(v.agents.groups[1].entries[0].address, "t1", "most recent first within Needs you");
}

trait WithParent {
    fn with_parent(self, p: &str) -> Self;
}

impl WithParent for HcTerminal {
    fn with_parent(mut self, p: &str) -> Self {
        self.parent = Some(p.into());
        self
    }
}

#[test]
fn grouped_by_space() {
    let f = Fixture::new();
    let v = f.view(Settings::from_values("click", "true", "space", "show"), &mut Prefs::default());
    let g: Vec<(&str, &str)> = v.agents.groups.iter().map(|g| (g.id.as_str(), g.title.as_str())).collect();
    assert_eq!(g, [("pinned", "Pinned"), ("space:sp-api", "api"), ("space:lab/sp-gpu", "gpu")]);
    let api: Vec<&str> = v.agents.groups[1].entries.iter().filter(|e| e.kind == EntryKind::Agent).map(|e| e.address.as_str()).collect();
    assert_eq!(api, ["t1", "t3", "t9"], "layout order: pane order, then the pending tab");
    assert_eq!(v.agents.groups[1].entries[0].title, "server", "the header names the space; the row its tab");
}

#[test]
fn manual_nesting_labels() {
    let mut f = Fixture::new();
    let parents = agent_parents(&f.terminals, "c0ffee");
    assert_eq!(parents.get("t4").map(String::as_str), Some("t3"));
    let set = |f: &mut Fixture, a: &str, v: &str| {
        f.terminals.get_mut(a).unwrap().labels.insert(NEST_LABEL.into(), v.into());
    };
    set(&mut f, "t4", "t3@999");
    assert!(!agent_parents(&f.terminals, "c0ffee").contains_key("t4"), "created_ms mismatch: a reused address");
    set(&mut f, "t4", "=core:c0ffee/t3");
    assert_eq!(agent_parents(&f.terminals, "c0ffee").get("t4").map(String::as_str), Some("t3"));
    set(&mut f, "t4", "=core:beef/t3");
    assert!(!agent_parents(&f.terminals, "c0ffee").contains_key("t4"), "another core this phone can't name");
    set(&mut f, "t4", "=lab/t1");
    assert_eq!(agent_parents(&f.terminals, "c0ffee").get("t4").map(String::as_str), Some("lab/t1"));
    set(&mut f, "t4", "t3");
    set(&mut f, "t3", "t4");
    let p = agent_parents(&f.terminals, "c0ffee");
    assert!(!p.contains_key("t3") && !p.contains_key("t4"), "a loop is dropped");
    set(&mut f, "t3", "t3");
    set(&mut f, "t4", "$(id)");
    assert!(agent_parents(&f.terminals, "c0ffee").is_empty());
}

#[test]
fn selection_is_phone_local_and_defaults_to_the_first() {
    let f = Fixture::new();
    let mut prefs = Prefs::default();
    let v = f.view(Settings::default(), &mut prefs);
    assert_eq!((v.active_space.as_deref(), v.active_tab.as_deref(), v.active_pane.as_deref()), (Some("sp-api"), Some("tb-server"), Some("p1")));
    assert_eq!(v.strip.len(), 3);
    assert_eq!(v.panes.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["p1", "p2", "p3"]);
    prefs.select_tab("sp-api", "tb-server");
    prefs.select_pane("tb-server", "p3");
    prefs.zoomed = true;
    let v = f.view(Settings::default(), &mut prefs);
    assert_eq!((v.active_pane.as_deref(), v.zoomed), (Some("p3"), true));
    assert!(v.panes[2].active && !v.panes[0].active);
    prefs.select_space("lab/sp-gpu");
    let v = f.view(Settings::default(), &mut prefs);
    assert_eq!((v.active_tab.as_deref(), v.zoomed), (Some("lab/tb-gpu"), false));
    assert!(v.spaces.iter().find(|s| s.id == "lab/sp-gpu").unwrap().active);
    prefs.select_space("sp-gone");
    let v = f.view(Settings::default(), &mut prefs);
    assert_eq!(v.active_space.as_deref(), Some("sp-api"), "a space that's gone: the first");
}

#[test]
fn nested_spaces_fold_and_git_follows_represent() {
    let mut f = Fixture::new();
    let mut prefs = Prefs::default();
    prefs.toggle_space_fold("sp-web");
    let v = f.view(Settings::default(), &mut prefs);
    let web = v.spaces.iter().find(|s| s.id == "sp-web").unwrap();
    assert_eq!((web.kids, web.folded), (1, true));
    assert!(!v.spaces.iter().any(|s| s.id == "sp-docs"), "folded away");
    // A selected space folded away: the folded space above it stands in, so Tabs and Panes have a
    // drawn space to show.
    prefs.select_space("sp-docs");
    let v = f.view(Settings::default(), &mut prefs);
    assert_eq!((v.active_space.as_deref(), v.active_tab.as_deref()), (Some("sp-web"), Some("tb-web")));
    assert!(v.spaces.iter().any(|s| s.id == "sp-web" && s.active));
    prefs.toggle_space_fold("sp-web");
    let v = f.view(Settings::default(), &mut prefs);
    assert_eq!(v.active_space.as_deref(), Some("sp-docs"), "unfolded: the choice is back");
    prefs.toggle_space_fold("sp-web");
    // A chosen tab (represent) moves the space's folder, so its git.
    f.nest.get_mut("").unwrap().represent.insert("sp-api".into(), "tb-tests".into());
    f.terminals.get_mut("t4").unwrap().cwd = Some("/src/api/tests".into());
    let locs = git_locations(&f.world());
    assert!(locs[""].contains(&"/src/api/tests".to_owned()), "{locs:?}");
    let v = f.view(Settings::default(), &mut prefs);
    assert_eq!(v.spaces[0].git, None, "no git known for the chosen tab's folder yet");
    // A loop in the nest file is ignored.
    f.nest.get_mut("").unwrap().spaces.insert("sp-web".into(), "sp-docs".into());
    let v = f.view(Settings::default(), &mut Prefs::default());
    assert!(v.spaces.iter().all(|s| s.depth == 0));
}

#[test]
fn colours_are_assigned_once_and_saved() {
    let f = Fixture::new();
    let mut prefs = Prefs::default();
    let (_, changed) = build(&f.world(), Settings::default(), &mut prefs, true);
    assert!(changed);
    let (v, changed) = build(&f.world(), Settings::default(), &mut prefs, true);
    assert!(!changed);
    assert_eq!(v.spaces.iter().map(|s| s.color.clone().unwrap()).collect::<Vec<_>>(), ["cyan", "yellow", "blue", "magenta"]);
}

#[test]
fn ages_and_tab_ids() {
    assert_eq!([age(0), age(59_999), age(5 * 60_000), age(3 * 3_600_000), age(50 * 3_600_000)], ["<1m", "<1m", "5m", "3h", "2d"]);
    let a = new_tab_id();
    assert!(a.len() == 34 && a.starts_with("tb") && a[2..].chars().all(|c| c.is_ascii_hexdigit()), "{a}");
    assert_ne!(a, new_tab_id());
    assert!(is_id(&a));
}

#[test]
fn an_empty_world_is_fine() {
    let terminals = BTreeMap::new();
    let (git, nest) = (BTreeMap::new(), BTreeMap::new());
    let w = World { docs: &[], terminals: &terminals, git: &git, nest: &nest, core_id: "" };
    let (v, _) = build(&w, Settings::default(), &mut Prefs::default(), true);
    assert!(v.spaces.is_empty() && v.agents.groups.is_empty() && v.active_space.is_none());
}

#[test]
fn hc_error_reads_as_needs_you() {
    let t = term(agent("t1", "error", 1));
    assert_eq!(terminal_status(&t), Some(Status::Blocked));
    let t = term(agent("t1", "thinking", 1));
    assert_eq!(terminal_status(&t), Some(Status::Idle), "an unknown word: idle");
    let mut v = agent("t1", "working", 1);
    v["state"] = json!("finished");
    assert_eq!(terminal_status(&term(v)), None, "not live: no status");
}

#[test]
fn focus_follows_the_picked_pane_or_agent() {
    let f = Fixture::new();
    let mut prefs = Prefs::default();
    assert_eq!(f.view(Settings::default(), &mut prefs).focused, None, "nothing picked: nothing focused");
    // A pane picked (Panes, Tabs' switcher, Spaces' pane rows): its terminal.
    prefs.select_pane("tb-server", "p3");
    assert_eq!(f.view(Settings::default(), &mut prefs).focused.as_deref(), Some("t3"));
    // A space or a tab picked: that tab's selected pane.
    prefs.select_space("sp-web");
    assert_eq!(f.view(Settings::default(), &mut prefs).focused.as_deref(), Some("t5"));
    prefs.select_tab("sp-api", "tb-tests");
    assert_eq!(f.view(Settings::default(), &mut prefs).focused.as_deref(), Some("t4"));
    // An agent picked: the agent, with where it lives selected; a helper outside the layout too.
    prefs.focus_agent("t2", Some("sp-api"), Some("tb-server"), Some("p2"));
    let v = f.view(Settings::default(), &mut prefs);
    assert_eq!((v.focused.as_deref(), v.active_tab.as_deref(), v.active_pane.as_deref()), (Some("t2"), Some("tb-server"), Some("p2")));
    prefs.focus_agent("t8", None, None, None);
    let v = f.view(Settings::default(), &mut prefs);
    assert_eq!((v.focused.as_deref(), v.active_pane.as_deref()), (Some("t8"), Some("p2")), "a helper with no pane");
    // Picking a pane again moves focus off the agent.
    prefs.select_pane("tb-server", "p1");
    assert_eq!(f.view(Settings::default(), &mut prefs).focused.as_deref(), Some("t1"));
    // A focused agent that ends falls back to the selected pane; the choice survives a relaunch.
    prefs.focus_agent("t10", None, None, None);
    let mut back = Prefs::from_json(Some(&prefs.to_json()));
    assert_eq!((back.focus.as_deref(), back.follow), (Some("t10"), true));
    let v = f.view(Settings::default(), &mut back);
    assert_eq!(v.focused.as_deref(), Some("t1"), "t10 has finished: pruned, the pane's terminal");
    assert_eq!(back.focus, None);
    prefs.focus_agent("bad;id", None, None, None);
    assert_eq!(prefs.focus.as_deref(), Some("t10"), "a bad address is refused");
}
