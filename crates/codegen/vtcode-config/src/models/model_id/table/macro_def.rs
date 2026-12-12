//! Definition of the `model_id_table!` macro used by the model catalog table.
//!
//! Kept separate from the table rows so the generated accessors and the row
//! data are independent concerns. The macro is imported into the parent module
//! with `#[macro_use]`, so invocations in the per-provider sibling modules
//! are unchanged and all resolved paths (`ModelId`, `Provider`, `models::*`)
//! still bind at the invocation site.
//!
//! Each provider file's invocation opens with a `fns:` block naming its
//! generated accessors. `table/mod.rs` aggregates the per-provider accessors
//! in legacy row order; a missing row still falls through to `None` and is
//! caught by the table tests.

macro_rules! model_id_table {
    (
        fns: {
            id: $id_fn:ident,
            display: $display_fn:ident,
            description: $description_fn:ident,
            provider: $provider_fn:ident,
            parse: $parse_fn:ident $(,)?
        },
        $(
            $variant:ident {
                provider: $provider:ident,
                id: $id:expr,
                $( parse: [ $( $parse:expr ),* $(,)? ], )?
                display: $display:expr,
                description: $description:expr $(,)?
            }
        ),* $(,)?
    ) => {
        impl ModelId {
            pub(super) fn $id_fn(&self) -> Option<&'static str> {
                match self {
                    $( ModelId::$variant => Some($id), )*
                    _ => None,
                }
            }

            pub(super) fn $display_fn(&self) -> Option<&'static str> {
                match self {
                    $( ModelId::$variant => Some($display), )*
                    _ => None,
                }
            }

            pub(super) fn $description_fn(&self) -> Option<&'static str> {
                match self {
                    $( ModelId::$variant => Some($description), )*
                    _ => None,
                }
            }

            pub(super) fn $provider_fn(&self) -> Option<Provider> {
                match self {
                    $( ModelId::$variant => Some(Provider::$provider), )*
                    _ => None,
                }
            }

            /// Resolve a bare model string to a table-backed variant.
            /// Checked in row order so shared strings keep legacy resolution.
            pub(super) fn $parse_fn(s: &str) -> Option<ModelId> {
                $(
                    $( $( if s == $parse { return Some(ModelId::$variant); } )* )*
                    model_id_table!(@default_parse s, $variant, $id $(, [$($parse),*] )? );
                )*
                None
            }
        }
    };

    // No `parse` field: the canonical `id` is the only string that resolves.
    (@default_parse $s:ident, $variant:ident, $id:expr) => {
        if $s == $id { return Some(ModelId::$variant); }
    };
    // Explicit `parse: []`: picker-only, never resolved from the table.
    (@default_parse $s:ident, $variant:ident, $id:expr, []) => {
        let _ = ($s, $id);
    };
    // Explicit parse list: those strings already cover resolution.
    (@default_parse $s:ident, $variant:ident, $id:expr, [$($parse:expr),+ $(,)?]) => {
        let _ = ($s, $id);
    };
}
