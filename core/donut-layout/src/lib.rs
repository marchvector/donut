//! Layouts: declarative views over the hc terminal table, shared by iOS and Android.
//!
//! A [`LayoutSpec`] says which terminals to show (a [`Filter`]), how to group them
//! ([`GroupBy`]), how to order them ([`Sort`]) and what each card shows ([`Card`]).
//! [`evaluate`] turns a spec plus the live [`donut_hc::Table`] into a [`View`]: titled groups of
//! items that a native renderer draws without knowing which layout it is.
//!
//! Specs come from [`builtins`] and from the user's hc doc `donut.layouts`
//! ([`user_layouts`]), which is untrusted and parsed strictly. The schema is in `docs/LAYOUTS.md`.
//!
//! The crate is sans IO: grouping by repo or team needs facts the table lacks, which the caller
//! resolves and passes in a [`Context`] (see [`cwds`] for the cwds worth resolving, and
//! [`GIT_ROOTS_COMMAND`] for resolving them on the host in one exec).
//!
//! [`wall`] holds the Wall layout's shared logic: grid columns and the `terminal.read` throttle.

mod board;
mod builtin;
mod eval;
mod repo;
pub mod fleet;
mod spec;
pub mod wall;

pub use board::{lane_of, read_rows, screen_tail, Lane, MAX_LINE};
pub use builtin::{builtins, is_builtin, user_layouts};
pub use repo::{git_roots_input, normal_dir, parse_git_roots, RepoFact, GIT_MISSING_EXIT, GIT_ROOTS_COMMAND, MAX_GIT_DIRS, MAX_GIT_OUTPUT};
pub use fleet::{fleet, Fleet, FleetHost, FleetItem, HostInput, HostState};
pub use eval::{cwds, evaluate, evaluate_table, machine_of, matches, status_word, Context, Group, Item, View, MAX_GROUPS, MAX_ITEMS};
pub use spec::{
    depth, is_id, parse_doc, parse_group_by, parse_spec, parse_value, printable, Card, Filter, GroupBy, LayoutSpec, Sort, SpecError, Style,
    DEFAULT_TAIL_LINES, DOC_VERSION, MAX_DEPTH, MAX_DOC_BYTES, MAX_LAYOUTS, MAX_TAIL_LINES,
};

/// Find a layout by id: built-ins first, then the user's.
pub fn find<'a>(id: &str, user: &'a [LayoutSpec]) -> Option<&'a LayoutSpec> {
    builtins().iter().find(|s| s.id == id).or_else(|| user.iter().find(|s| s.id == id))
}
