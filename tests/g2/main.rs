//! One of four integration test programs, one module per test file: four and not one per file
//! because each test program links all of fp again; one per file made a 4028 MiB warm target
//! folder against 1344 MiB for four.
mod activity_read;
mod clones;
#[path = "../common/mod.rs"]
mod common;
mod config_globs;
mod copy_covariates;
mod copy_exposures;
mod copy_freeze;
mod copy_history;
mod copy_lineage;
mod exclude;
#[path = "../common/fence.rs"]
mod fence;
mod file_cache;
mod generated_named;
mod global_sharing;
mod hook;
mod mine_sources;
mod missing_path;
mod names_graph;
mod overview;
mod overview_copies;
mod repeats;
mod research_scripts;
mod review_studying;
mod review_submodule;
#[path = "../common/runnable.rs"]
mod runnable_helper;
mod rust_graph;
mod unpack_zst;
mod visible;
