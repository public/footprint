pub struct E;

#[cfg(test)]
pub(crate) mod tests {
    use crate::b::B;

    pub fn helper() -> Option<B> {
        None
    }
}
