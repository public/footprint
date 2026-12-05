mod cmd;

use cmd::run;
use fx_core::store;
use serde::Serialize;

pub const VERSION: &str = "1";

fn main() {
    run();
}
