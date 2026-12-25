//! Turning agent sessions into activity records (see `crate::events`).

pub mod agents;
pub mod checkouts;
pub mod claude;
pub mod context;
pub mod git;
pub mod hook;
pub mod join;
pub mod ledger;
pub mod loops;
pub mod openhands;
pub mod outcomes;
pub mod pi;
pub mod ranking;
pub mod reads;
pub mod report;
pub mod shell;
pub mod shell_eval;
pub(crate) mod snapshot_tree;
pub mod steps;
pub mod szz;
pub mod tokens;
pub mod waste;
