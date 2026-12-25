//! Native calculator's shared arithmetic and input API.
//! The evaluator does not depend on the kernel, UI, or guest startup code.

#![no_std]
extern crate alloc;

pub mod client_input;
pub mod controls;
pub mod session;
pub mod view;

pub use orbita_calc::{CalcError, Decimal, MAX_GROUP_DEPTH, Mode, Number, editor, evaluate, evaluate_decimal};
