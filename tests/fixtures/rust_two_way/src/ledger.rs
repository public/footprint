use crate::Result;
use crate::reader::Reader;

pub struct Ledger;

impl Ledger {
    pub fn read(&self, r: &Reader) -> Result<usize> {
        Ok(r.len())
    }
}
