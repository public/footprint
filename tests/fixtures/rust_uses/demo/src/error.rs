use crate::parser::Error as ParseError;

pub enum Error {
    Parse(ParseError),
}
