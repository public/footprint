use crate::a::A;

pub fn c() -> Option<A> {
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn c_works() {}
}
