use crate::ledger::Ledger;

pub struct Reader(Vec<Ledger>);

impl Reader {
    pub fn len(&self) -> usize {
        self.0.len()
    }
}
