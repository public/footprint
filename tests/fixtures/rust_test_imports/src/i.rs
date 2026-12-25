#[cfg(any(test, feature = "extra"))]
pub fn i() -> Option<crate::b::B> {
    None
}
