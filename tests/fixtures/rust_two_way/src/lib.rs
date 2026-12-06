mod ledger;
mod reader;

pub use ledger::Ledger;
pub use reader::Reader;

pub type Result<T> = std::result::Result<T, String>;
