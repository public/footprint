//! footprint: static code metrics that predict how much context an agent needs to change code.

pub mod branches;
pub mod check;
pub mod cohesion;
pub mod config;
pub mod db;
pub mod events;
pub mod graph;
pub mod hazards;
pub mod history;
pub mod imports;
pub mod lang;
pub mod locality;
pub mod measure;
pub mod mine;
pub mod models;
pub mod nesting;
pub mod overview;
pub mod project;
pub mod report;
pub mod resolve;
pub mod selection;
pub mod show;
pub mod splits;
pub mod stats;
pub mod testcode;
pub mod walk;
