#[path = "bar/baz/foo.rs"]
mod foo;
use self::foo::Bar;

mod n {
    #[path = "qwe.rs"]
    pub mod q;
}
use self::n::q::Q;

#[path = "models"]
mod m {
    pub mod user;
}

#[path = "module/m2.rs"]
mod module;
use module::submod::Sub;

mod deep;
