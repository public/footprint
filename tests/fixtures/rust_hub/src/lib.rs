mod alpha;
mod beta;
mod delta;
mod gamma;
mod kinds;
mod shapes;

pub use alpha::Alpha;
pub use beta::Beta as Second;
pub use gamma::Gamma;
pub use kinds::*;
pub use shapes::{Circle, Square};

/// Defined in the root itself: users keep their edge to lib.rs.
pub struct Clock;
