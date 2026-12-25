//! A small, statically checked rule language for `engine-core`.
#![allow(dead_code)] // The front end has no caller until `compile` exists.

mod ast;
mod check;
mod diagnostic;
mod lexer;
mod parser;

pub use diagnostic::{Diagnostic, Pos};
