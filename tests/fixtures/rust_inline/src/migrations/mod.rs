// The build script writes `mod m0001;` and so on.
include!(concat!(env!("OUT_DIR"), "/migrations.rs"));
