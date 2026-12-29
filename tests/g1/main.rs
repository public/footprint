//! One of four integration test programs, one module per test file: four and not one per file
//! because each test program links all of fp again; one per file made a 4028 MiB warm target
//! folder against 1344 MiB for four.
mod attributes;
#[path = "../common/mod.rs"]
mod common;
mod dead;
mod failed_tools;
mod history;
mod join_subdir;
mod mine_steps;
mod reading;
mod report_cli;
mod review_pointer;
mod test_links;
mod test_reach;
mod validate;

mod opaque_names;

mod name_null;
