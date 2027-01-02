//! Protection for hidden configuration files: changing one needs the user's
//! approval, and every request is written to a hash-chained audit log.

mod audit;
mod guardian;

pub(crate) use audit::AccessType;
pub use guardian::init_global_guardian;
pub(crate) use guardian::{AccessRequest, DotfileGuardian, get_global_guardian};
