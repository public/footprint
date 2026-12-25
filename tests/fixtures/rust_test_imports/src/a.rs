pub struct A;

#[cfg(test)]
mod tests {
    use crate::b::B;

    #[test]
    fn a_needs_b_to_be_tested() {
        let _ = B;
    }
}
