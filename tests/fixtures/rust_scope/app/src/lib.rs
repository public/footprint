// Inline modules are names in scope: `util` here is the inline module, not the util crate.
mod util {
    pub fn x() {}
}

pub mod a {
    use self::b::X;

    pub mod b {
        pub struct X;
    }

    pub mod c {
        pub struct Y;
    }

    pub struct Z {
        pub x: X,
        pub y: c::Y,
    }
}

pub mod alpha {
    use chrono::Utc;
    use delta::ATrait;

    mod delta {
        pub trait ATrait {}
    }

    pub fn now() -> Option<Utc> {
        None
    }
}

pub fn f() {
    util::x()
}
