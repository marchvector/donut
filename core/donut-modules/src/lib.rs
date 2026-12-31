//! donut's modules (#71): every part of the app is a module a person can turn on or off and
//! configure per host, and a module only works when the host has what it needs.
//!
//! - [`registry`]: the modules, their stable ids, settings and required capabilities.
//! - [`settings`]: per-host choices, stored by the apps as JSON (migrating from nothing).
//! - [`probe`]: the one bounded shell script run per connect, and its strict parser.
//! - [`status`]: availability (on and capabilities met) and the shells' placement.
//! - [`work`], [`github`], [`jira`]: the Work modules' host CLIs (gh, twg): fixed commands, input
//!   on stdin, strict parsing (#76, #77).
//! - [`setup`]: guided host setup (#78): the setup actions as plans of exact commands.
//!
//! Sans IO: donut-ffi runs the probe over SSH and exports all of this. See docs/MODULES.md.

pub mod account;
pub mod github;
pub mod jira;
pub mod probe;
pub mod registry;
pub mod settings;
pub mod setup;
pub mod status;
pub mod work;

pub use probe::{parse_probe, AuthState, HostFacts, NotAProbe, NotifierState, PROBE_COMMAND};
pub use registry::{Capability, Column, ModuleId, ModuleSpec, PhoneTab, SettingKind, SettingSpec, REGISTRY};
pub use settings::HostSettings;
pub use status::{hosts_beside_host, shell, status, statuses, work_placement, ModuleState, ModuleStatus, ShellPlan, ShellTab, WorkPlacement, WORK_COLUMN_MIN_WIDTH};
