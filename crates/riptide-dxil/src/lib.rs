//! Console DXIL 3.7 bitcode reader, the input half of the typed-load converter.
//!
//! DXIL fixes the LLVM 3.7 bitcode format (`BC C0 DE`, abbreviated records).
//! The translator's writer emits that format; this crate reads a console module
//! into a record tree and, later, a typed module the writer can consume. It does
//! not serialize anything, and it does not touch the title or a device.

pub mod bitcode;
pub mod constants;
pub mod function;
pub mod lower;
pub mod metadata;
pub mod module;
pub mod pass;
pub mod patch;
pub mod types;

pub use bitcode::{Block, Error, Operand, Record, parse};
pub use constants::{ConstKind, Constant, ConstantTable};
pub use function::{BasicBlock, FunctionBody, Inst, Op, Term, ValueRef};
pub use lower::{TypedLoadLowering, lower, lower_target, lower_with};
pub use metadata::{MdDef, Metadata};
pub use module::Module;
pub use pass::{drop_calls, drop_calls_window};
pub use patch::patch_typed_load;
pub use types::{TyId, TypeDef, TypeTable};
