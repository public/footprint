#[cfg(test)]
mod tests {
    use crate::b::B;

    #[test]
    fn d_works() {
        let _ = B(None);
    }
}

use crate::b::B;

pub fn d() -> Option<B> {
    None
}
