mod a;
mod app;
mod b;
mod error;
mod event;
mod m;
mod model;
mod node;
mod orphans;
mod parser;
mod util;

pub use node::Parsed;

pub fn run() {
    // A path dependency whose directory isn't named for its package.
    otherpackage::dummy();
}
