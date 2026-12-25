use crate::a::A;
use crate::b::B;

pub fn both() -> (Option<A>, Option<B>) {
    (None, None)
}

mod inner;
