mod inner {
    #![cfg(test)]
    use crate::b::B;

    #[test]
    fn inner_tests_import_b() {
        let _: Option<B> = None;
    }
}
