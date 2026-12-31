//! herdr-app's layout on the phone (#72 #73): the `herdr-app` doc parsed ([`doc`]), joined to
//! hc's terminals into spaces, tabs, panes and an agents list ([`view`]), with space git info
//! ([`git`]), the read-only `~/.herdr-nest.json` ([`nest`]) and what is the phone's own: colours,
//! folds, selection ([`prefs`]). Sans IO. Spec: docs/HERDR.md.
//!
//! The phone never changes layout structure: nothing here writes the doc, and no rename, move,
//! close or split exists. Writing a label (`herdr.pinned`) and starting a tab with `terminal.run`
//! and `herdr.space` / `herdr.tab` labels are allowed.

pub mod doc;
pub mod exec;
pub mod git;
pub mod nest;
pub mod prefs;
pub mod start;
pub mod view;

pub use doc::{Doc, DOC_NAME};
pub use git::GitInfo;
pub use nest::NestFile;
pub use prefs::Prefs;
pub use view::{build, Settings, Status, View, World};
