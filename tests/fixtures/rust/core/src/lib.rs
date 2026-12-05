mod kind;
pub mod store;

pub use kind::Kind;

pub struct Ledger;

#[cfg(kani)]
#[path = "extra/proofs.rs"]
mod proofs;
