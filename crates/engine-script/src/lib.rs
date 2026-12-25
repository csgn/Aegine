//! A small, statically checked rule language for `engine-core`.
#![allow(dead_code)] // The front end has no caller until `compile` exists.

mod diagnostic;
mod lexer;

pub use diagnostic::{Diagnostic, Pos};
