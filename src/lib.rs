//! footprint: static code metrics that predict how much context an agent needs to change code.

pub mod check;
pub mod graph;
pub mod imports;
pub mod lang;
pub mod locality;
pub mod measure;
pub mod report;
pub mod resolve;
pub mod show;
pub mod walk;
