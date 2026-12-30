//! One of four integration test programs, one module per test file: four and not one per file
//! because each test program links all of fp again; one per file made a 4028 MiB warm target
//! folder against 1344 MiB for four.
mod activity_export;
#[path = "../common/mod.rs"]
mod common;
mod copies_setting;
mod db_cli;
mod deep_expr;
mod dotdot_link_root;
#[path = "../common/fence.rs"]
mod fence;
mod go_graph;
mod guidance;
mod license_cmd;
mod pi_sessions;
mod plan_copies;
mod plan_studying;
mod project;
mod runnable;
#[path = "../common/runnable.rs"]
mod runnable_helper;
mod selection;
mod show_check;
mod splits;
mod typescript_graph;
mod unborn;
mod unreadable;
