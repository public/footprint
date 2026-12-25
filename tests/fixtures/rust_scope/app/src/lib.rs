// Inline modules are names in scope: `util` here is the inline module, not the util crate.
mod util {
    pub fn x() {}
}

// A path starting with the name of an inline module declared in the same scope.
pub mod outer {
    pub mod left {
        pub fn value() -> u8 {
            1
        }

        pub mod deep {
            pub fn bottom() -> u8 {
                super::value()
            }
        }
    }

    pub mod right {
        pub fn twice() -> u8 {
            2
        }
    }

    pub fn total() -> u8 {
        right::twice() + left::deep::bottom()
    }
}

// A `use` of an inline module declared right beside it.
pub mod metrics {
    use chrono::Utc;
    use gauge::read;

    mod gauge {
        pub struct Reading;

        pub fn read() -> Reading {
            Reading
        }
    }

    pub fn now() -> Option<Utc> {
        let _ = read();
        None
    }
}

pub fn f() {
    util::x()
}
