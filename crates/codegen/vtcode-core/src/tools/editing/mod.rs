pub mod patch;

pub(crate) use patch::looks_like_vte_patch;
pub use patch::{Patch, PatchError, PatchLine, PatchOperation};
