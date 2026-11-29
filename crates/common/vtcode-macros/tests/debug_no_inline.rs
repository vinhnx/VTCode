//! Output-equivalence tests for `DebugNoInline`.
//!
//! The derive must produce byte-identical output to the standard `Debug` derive
//! for every type shape; only the inlining hint differs. Each shell below defines
//! the same types twice — once with `#[derive(Debug)]`, once with
//! `#[derive(DebugNoInline)]` — so the printed type/variant names also match, and
//! compares them in both compact and alternate (`{:#?}`) modes.

#![allow(
    dead_code,
    reason = "twin type definitions exist only to exercise derived Debug output"
)]

fn assert_same<Expected: std::fmt::Debug, Actual: std::fmt::Debug>(expected: &Expected, actual: &Actual) {
    assert_eq!(format!("{expected:?}"), format!("{actual:?}"), "compact Debug output diverged from the std derive");
    assert_eq!(
        format!("{expected:#?}"),
        format!("{actual:#?}"),
        "alternate Debug output diverged from the std derive"
    );
}

mod std_types {
    #[derive(Debug)]
    pub struct Unit;

    #[derive(Debug)]
    pub struct Named {
        pub alpha: u32,
        pub beta: String,
    }

    #[derive(Debug)]
    pub struct EmptyNamed {}

    #[derive(Debug)]
    pub struct Tuple(pub u8, pub i64);

    #[derive(Debug)]
    pub struct EmptyTuple();

    #[derive(Debug)]
    pub struct Raw {
        pub r#type: String,
        pub r#match: u8,
    }

    #[derive(Debug)]
    pub enum Mixed {
        Unit,
        Named { x: i32, y: Vec<u8> },
        Tuple(Option<u8>, &'static str),
        EmptyNamed {},
        EmptyTuple(),
    }

    #[derive(Debug)]
    pub enum Never {}

    /// Ten variants crosses the C-like path threshold; `r#type` checks that raw
    /// prefixes are stripped exactly like the built-in derive.
    #[allow(
        non_camel_case_types,
        reason = "raw-identifier variant must stay lowercase to mirror std derive output"
    )]
    #[derive(Debug)]
    pub enum CLike {
        Alpha,
        Beta,
        Gamma,
        Delta,
        Epsilon,
        Zeta,
        Eta,
        Theta,
        Iota,
        r#type,
    }

    /// Crosses the large-enum threshold with data-carrying shapes as well as
    /// unit variants, including raw identifiers and empty field lists.
    #[allow(
        non_camel_case_types,
        reason = "raw-identifier variant must stay lowercase to mirror std derive output"
    )]
    #[derive(Debug)]
    pub enum LargeMixed {
        Alpha,
        Beta(u8),
        Gamma(String, u8),
        Delta { x: i32, y: Vec<u8> },
        Epsilon {},
        Zeta(),
        Eta,
        r#type { r#match: u8 },
    }

    #[derive(Debug)]
    pub enum TinyCLike {
        Alpha,
        Beta,
    }

    #[derive(Debug)]
    pub struct Generic<T, U> {
        pub first: T,
        pub second: U,
    }

    #[derive(Debug)]
    pub enum GenericEnum<T> {
        None,
        Some(T),
    }

    #[derive(Debug)]
    pub struct WithLifetime<'a> {
        pub name: &'a str,
    }

    #[derive(Debug)]
    pub struct WithWhereClause<T>
    where
        T: Clone,
    {
        pub value: T,
    }

    #[derive(Debug)]
    pub enum RawEnum {
        Named { r#type: String },
    }

    #[derive(Debug)]
    pub struct Inner {
        pub value: u8,
    }

    #[derive(Debug)]
    pub struct Outer {
        pub inner: Inner,
        pub name: String,
    }
}

mod no_inline_types {
    use vtcode_macros::DebugNoInline;

    #[derive(DebugNoInline)]
    pub struct Unit;

    #[derive(DebugNoInline)]
    pub struct Named {
        pub alpha: u32,
        pub beta: String,
    }

    #[derive(DebugNoInline)]
    pub struct EmptyNamed {}

    #[derive(DebugNoInline)]
    pub struct Tuple(pub u8, pub i64);

    #[derive(DebugNoInline)]
    pub struct EmptyTuple();

    #[derive(DebugNoInline)]
    pub struct Raw {
        pub r#type: String,
        pub r#match: u8,
    }

    #[derive(DebugNoInline)]
    pub enum Mixed {
        Unit,
        Named { x: i32, y: Vec<u8> },
        Tuple(Option<u8>, &'static str),
        EmptyNamed {},
        EmptyTuple(),
    }

    #[derive(DebugNoInline)]
    pub enum Never {}

    #[allow(
        non_camel_case_types,
        reason = "raw-identifier variant must stay lowercase to mirror std derive output"
    )]
    #[derive(DebugNoInline)]
    pub enum CLike {
        Alpha,
        Beta,
        Gamma,
        Delta,
        Epsilon,
        Zeta,
        Eta,
        Theta,
        Iota,
        r#type,
    }

    #[allow(
        non_camel_case_types,
        reason = "raw-identifier variant must stay lowercase to mirror std derive output"
    )]
    #[derive(DebugNoInline)]
    pub enum LargeMixed {
        Alpha,
        Beta(u8),
        Gamma(String, u8),
        Delta { x: i32, y: Vec<u8> },
        Epsilon {},
        Zeta(),
        Eta,
        r#type { r#match: u8 },
    }

    #[derive(DebugNoInline)]
    pub enum TinyCLike {
        Alpha,
        Beta,
    }

    #[derive(DebugNoInline)]
    pub struct Generic<T, U> {
        pub first: T,
        pub second: U,
    }

    #[derive(DebugNoInline)]
    pub enum GenericEnum<T> {
        None,
        Some(T),
    }

    #[derive(DebugNoInline)]
    pub struct WithLifetime<'a> {
        pub name: &'a str,
    }

    #[derive(DebugNoInline)]
    pub struct WithWhereClause<T>
    where
        T: Clone,
    {
        pub value: T,
    }

    #[derive(DebugNoInline)]
    pub enum RawEnum {
        Named { r#type: String },
    }

    #[derive(DebugNoInline)]
    pub struct Inner {
        pub value: u8,
    }

    #[derive(DebugNoInline)]
    pub struct Outer {
        pub inner: Inner,
        pub name: String,
    }
}

#[test]
fn unit_struct_matches() {
    assert_same(&std_types::Unit, &no_inline_types::Unit);
}

#[test]
fn named_struct_matches() {
    let expected = std_types::Named { alpha: 7, beta: "x".to_string() };
    let actual = no_inline_types::Named { alpha: 7, beta: "x".to_string() };
    assert_same(&expected, &actual);
}

#[test]
fn empty_named_struct_matches() {
    assert_same(&std_types::EmptyNamed {}, &no_inline_types::EmptyNamed {});
}

#[test]
fn tuple_struct_matches() {
    assert_same(&std_types::Tuple(1, -2), &no_inline_types::Tuple(1, -2));
}

#[test]
fn empty_tuple_struct_matches() {
    assert_same(&std_types::EmptyTuple(), &no_inline_types::EmptyTuple());
}

#[test]
fn raw_identifier_fields_match() {
    let expected = std_types::Raw { r#type: "t".into(), r#match: 3 };
    let actual = no_inline_types::Raw { r#type: "t".into(), r#match: 3 };
    assert_same(&expected, &actual);
}

#[test]
fn enum_variants_match() {
    assert_same(&std_types::Mixed::Unit, &no_inline_types::Mixed::Unit);
    assert_same(
        &std_types::Mixed::Named { x: 1, y: vec![2, 3] },
        &no_inline_types::Mixed::Named { x: 1, y: vec![2, 3] },
    );
    assert_same(&std_types::Mixed::Tuple(Some(1), "s"), &no_inline_types::Mixed::Tuple(Some(1), "s"));
    assert_same(&std_types::Mixed::EmptyNamed {}, &no_inline_types::Mixed::EmptyNamed {});
    assert_same(&std_types::Mixed::EmptyTuple(), &no_inline_types::Mixed::EmptyTuple());
}

#[test]
fn generic_struct_matches() {
    assert_same(
        &std_types::Generic { first: 1u8, second: "s" },
        &no_inline_types::Generic { first: 1u8, second: "s" },
    );
}

#[test]
fn generic_enum_matches() {
    assert_same(&std_types::GenericEnum::<u8>::None, &no_inline_types::GenericEnum::<u8>::None);
    assert_same(&std_types::GenericEnum::Some(5u8), &no_inline_types::GenericEnum::Some(5u8));
}

#[test]
fn lifetime_struct_matches() {
    assert_same(&std_types::WithLifetime { name: "hi" }, &no_inline_types::WithLifetime { name: "hi" });
}

#[test]
fn where_clause_struct_matches() {
    assert_same(&std_types::WithWhereClause { value: 3u8 }, &no_inline_types::WithWhereClause { value: 3u8 });
}

#[test]
fn raw_identifier_enum_field_matches() {
    let expected = std_types::RawEnum::Named { r#type: "t".into() };
    let actual = no_inline_types::RawEnum::Named { r#type: "t".into() };
    assert_same(&expected, &actual);
}

#[test]
fn nested_struct_matches() {
    let expected = std_types::Outer {
        inner: std_types::Inner { value: 9 },
        name: "n".into(),
    };
    let actual = no_inline_types::Outer {
        inner: no_inline_types::Inner { value: 9 },
        name: "n".into(),
    };
    assert_same(&expected, &actual);
}

/// An empty (uninhabited) enum generates `match self {}`; assert the derive still
/// produces a valid `Debug` impl even though no value can be formatted.
#[test]
fn empty_enum_compiles_with_debug() {
    fn assert_debug<T: std::fmt::Debug>() {}
    assert_debug::<std_types::Never>();
    assert_debug::<no_inline_types::Never>();
}

/// Every variant of a large unit-only enum must print byte-identically to the
/// built-in derive, including the raw-identifier variant (prefix stripped).
#[test]
fn c_like_enum_matches_std_derive_for_every_variant() {
    let expected = [
        std_types::CLike::Alpha,
        std_types::CLike::Beta,
        std_types::CLike::Gamma,
        std_types::CLike::Delta,
        std_types::CLike::Epsilon,
        std_types::CLike::Zeta,
        std_types::CLike::Eta,
        std_types::CLike::Theta,
        std_types::CLike::Iota,
        std_types::CLike::r#type,
    ];
    let actual = [
        no_inline_types::CLike::Alpha,
        no_inline_types::CLike::Beta,
        no_inline_types::CLike::Gamma,
        no_inline_types::CLike::Delta,
        no_inline_types::CLike::Epsilon,
        no_inline_types::CLike::Zeta,
        no_inline_types::CLike::Eta,
        no_inline_types::CLike::Theta,
        no_inline_types::CLike::Iota,
        no_inline_types::CLike::r#type,
    ];
    for (expected, actual) in expected.iter().zip(actual.iter()) {
        assert_same(expected, actual);
    }
}

/// A large enum with data-carrying variants must still print byte-identically
/// to the built-in derive, including single-field tuples (which gain a trailing
/// comma if the name is written separately from an empty-name builder).
#[test]
fn large_mixed_enum_matches_std_derive_for_every_variant() {
    let expected = [
        std_types::LargeMixed::Alpha,
        std_types::LargeMixed::Beta(1),
        std_types::LargeMixed::Gamma("g".into(), 2),
        std_types::LargeMixed::Delta { x: 3, y: vec![4] },
        std_types::LargeMixed::Epsilon {},
        std_types::LargeMixed::Zeta(),
        std_types::LargeMixed::Eta,
        std_types::LargeMixed::r#type { r#match: 5 },
    ];
    let actual = [
        no_inline_types::LargeMixed::Alpha,
        no_inline_types::LargeMixed::Beta(1),
        no_inline_types::LargeMixed::Gamma("g".into(), 2),
        no_inline_types::LargeMixed::Delta { x: 3, y: vec![4] },
        no_inline_types::LargeMixed::Epsilon {},
        no_inline_types::LargeMixed::Zeta(),
        no_inline_types::LargeMixed::Eta,
        no_inline_types::LargeMixed::r#type { r#match: 5 },
    ];
    for (expected, actual) in expected.iter().zip(actual.iter()) {
        assert_same(expected, actual);
    }
}

/// Below the threshold the derive keeps the straightforward per-arm path.
#[test]
fn small_unit_only_enum_matches_std_derive() {
    assert_same(&std_types::TinyCLike::Alpha, &no_inline_types::TinyCLike::Alpha);
    assert_same(&std_types::TinyCLike::Beta, &no_inline_types::TinyCLike::Beta);
}
