//! One of four integration test programs, one module per test file: four and not one per file
//! because each test program links all of fp again; one per file made a 4028 MiB warm target
//! folder against 1344 MiB for four.
mod change;
mod change_dump;
#[path = "../common/mod.rs"]
mod common;
mod couple;
mod file_cache_roundtrip;
mod literals_graph;
mod loop_out;
mod mine_subdir;
mod model_findings;
mod non_ascii;
mod not_measured;
mod one_walk;
mod prior_failures;
mod python_graph;
mod repeat_change;
mod review_change;
mod review_paths;
#[path = "../common/runnable.rs"]
mod runnable_helper;
mod sanitize;
mod session_stream;
mod szz;
mod test_dirs;
