use crate::Kind;
use crate::Ledger;
use http::Request;
use std::collections::HashMap;

pub struct Thing(pub Ledger, pub Kind, pub HashMap<u8, u8>);
