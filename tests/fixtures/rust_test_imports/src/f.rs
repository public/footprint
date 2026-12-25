pub fn f() {}

#[cfg(test)]
mod tests {
    use crate::e::tests::helper;

    #[test]
    fn f_works() {
        let _ = helper();
    }
}
