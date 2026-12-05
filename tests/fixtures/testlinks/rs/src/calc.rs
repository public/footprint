pub fn add(a: u32, b: u32) -> u32 {
    if a > b { a + b } else { b + a }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds() {
        assert_eq!(add(1, 2), 3);
    }
}
