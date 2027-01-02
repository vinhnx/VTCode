//! Validation utilities for common operations
//!
//! This module follows the **"Parse, don't validate"** pattern:
//! boundary functions transform raw input into types that carry
//! their invariants (`NonEmptyString`, `NonEmptyVec`, `NonEmptySlice`),
//! so downstream code never re-checks.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as DeError};
use std::path::Path;

/// Validate that a string is non-empty
pub fn validate_non_empty(value: &str, field_name: &str) -> Result<()> {
    if value.trim().is_empty() {
        bail!("{field_name} cannot be empty");
    }
    Ok(())
}

/// Validate path exists
pub fn validate_path_exists(path: &Path, field_name: &str) -> Result<()> {
    if !path.exists() {
        bail!("{} path does not exist: {}", field_name, path.display());
    }
    Ok(())
}

/// Whether `origin` is a bare `http(s)://host[:port]` web origin: no wildcard,
/// whitespace, credentials, path (including a trailing slash), query, or fragment.
#[must_use]
pub fn is_valid_origin(origin: &str) -> bool {
    let Ok(parsed) = url::Url::parse(origin) else {
        return false;
    };
    origin == origin.trim()
        && !origin.chars().any(char::is_whitespace)
        && !origin.contains('*')
        && matches!(parsed.scheme(), "http" | "https")
        && parsed.host_str().is_some_and(|host| !host.is_empty())
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && (parsed.path().is_empty() || (parsed.path() == "/" && !origin.ends_with('/')))
        && parsed.query().is_none()
        && parsed.fragment().is_none()
}

/// Whether a parsed URL targets the local machine.
#[must_use]
pub fn is_loopback_url(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(address)) => address.octets()[0] == 127,
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        Some(url::Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        None => false,
    }
}

/// Validate an HTTP(S) URL that may carry credentials or private payloads.
///
/// HTTPS is required for non-loopback destinations. Plaintext HTTP remains
/// available only for local development servers on loopback addresses.
pub fn validate_secure_http_url(raw: &str, field_name: &str) -> Result<url::Url> {
    let parsed = url::Url::parse(raw).with_context(|| format!("{field_name} must be an absolute http(s) URL"))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        bail!("{field_name} must be an absolute http(s) URL with a host");
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        bail!("{field_name} must not contain embedded username or password credentials");
    }
    if parsed.scheme() == "http" && !is_loopback_url(&parsed) {
        bail!("{field_name} must use HTTPS for non-loopback destinations");
    }
    Ok(parsed)
}

/// Error returned when a value is empty where a non-empty string is required.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NonEmptyStringError {
    /// The input was empty or contained only whitespace.
    #[error("string must be non-empty")]
    Empty,
}

/// A validated string that is guaranteed to be non-empty after trimming.
///
/// Follows the **"Parse Don't Validate"** pattern (Ch 15): the constraint is
/// enforced at construction time via [`TryFrom`], so downstream code never
/// needs to re-check.
///
/// ```rust
/// use vtcode_commons::validation::NonEmptyString;
///
/// let name = NonEmptyString::try_from("hello").unwrap();
/// assert_eq!(name.as_str(), "hello");
///
/// assert!(NonEmptyString::try_from("").is_err());
/// assert!(NonEmptyString::try_from("   ").is_err());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NonEmptyString(String);

impl NonEmptyString {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_inner(self) -> String {
        self.0
    }
}

impl std::ops::Deref for NonEmptyString {
    type Target = str;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::borrow::Borrow<str> for NonEmptyString {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for NonEmptyString {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for NonEmptyString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl TryFrom<String> for NonEmptyString {
    type Error = NonEmptyStringError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value.trim().is_empty() {
            Err(NonEmptyStringError::Empty)
        } else {
            Ok(Self(value))
        }
    }
}

impl TryFrom<&str> for NonEmptyString {
    type Error = NonEmptyStringError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        if value.trim().is_empty() {
            Err(NonEmptyStringError::Empty)
        } else {
            Ok(Self(value.to_string()))
        }
    }
}

impl From<NonEmptyString> for String {
    fn from(value: NonEmptyString) -> Self {
        value.0
    }
}

impl Serialize for NonEmptyString {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for NonEmptyString {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        if raw.trim().is_empty() {
            return Err(D::Error::invalid_value(serde::de::Unexpected::Str(&raw), &"a non-empty string"));
        }
        Ok(Self(raw))
    }
}

/// Error returned when a collection is empty but at least one element is required.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("collection must contain at least one element")]
pub struct EmptyCollectionError;

/// A vector guaranteed to contain at least one element.
///
/// Follows the **"Parse, don't validate"** pattern: the non-empty invariant
/// is established once via [`NonEmptyVec::from_vec`] or `TryFrom<Vec<T>>`,
/// and [`NonEmptyVec::first`] is then infallible (returns `&T`, not `Option<&T>`).
///
/// The shape mirrors the `nonempty` crate discussed in Eli Bendersky's
/// "Rusty thoughts on Parse, don't validate": `head` holds the first element,
/// `tail` holds the rest, so no indexing or `unwrap` is needed downstream.
///
/// ```rust
/// use vtcode_commons::validation::NonEmptyVec;
///
/// let parsed = NonEmptyVec::from_vec(vec!["a", "b"]).expect("non-empty");
/// assert_eq!(parsed.first(), &"a");
/// assert!(NonEmptyVec::<String>::from_vec(Vec::new()).is_none());
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NonEmptyVec<T> {
    /// First element; always present.
    head: T,
    /// Remaining elements; possibly empty.
    tail: Vec<T>,
}

impl<T> NonEmptyVec<T> {
    /// Parse a `Vec` into a non-empty collection, returning `None` when empty.
    ///
    /// This is the single boundary where the invariant is established.
    /// Order is preserved: `head` is the original `vec[0]`.
    pub fn from_vec(vec: Vec<T>) -> Option<Self> {
        let mut iter = vec.into_iter();
        let head = iter.next()?;
        Some(Self { head, tail: iter.collect() })
    }

    /// Infallible access to the first element; no `Option` to re-check.
    #[must_use]
    pub const fn first(&self) -> &T {
        &self.head
    }

    /// Iterate over all elements in order.
    fn iter(&self) -> impl Iterator<Item = &T> {
        std::iter::once(&self.head).chain(self.tail.iter())
    }

    /// Consume into a plain `Vec`, preserving order.
    #[must_use]
    fn into_vec(self) -> Vec<T> {
        let mut vec = Vec::with_capacity(self.tail.len().saturating_add(1));
        vec.push(self.head);
        vec.extend(self.tail);
        vec
    }
}

impl<T> TryFrom<Vec<T>> for NonEmptyVec<T> {
    type Error = EmptyCollectionError;

    fn try_from(value: Vec<T>) -> std::result::Result<Self, Self::Error> {
        Self::from_vec(value).ok_or(EmptyCollectionError)
    }
}

impl<T> From<NonEmptyVec<T>> for Vec<T> {
    fn from(value: NonEmptyVec<T>) -> Self {
        value.into_vec()
    }
}

impl<T: Serialize> Serialize for NonEmptyVec<T> {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.collect_seq(self.iter())
    }
}

impl<'de, T> Deserialize<'de> for NonEmptyVec<T>
where
    T: Deserialize<'de>,
{
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = Vec::<T>::deserialize(deserializer)?;
        Self::from_vec(raw).ok_or_else(|| D::Error::invalid_length(0, &"a non-empty array"))
    }
}

/// A borrowed slice guaranteed to contain at least one element.
///
/// The borrowed counterpart to [`NonEmptyVec`]: parse once via
/// [`NonEmptySlice::from_slice`], then [`NonEmptySlice::first`] is
/// infallible. Avoids cloning large payloads (e.g. LLM `choices` arrays)
/// while still removing validate-then-index (`is_empty` + `[0]`) sites.
///
/// ```rust
/// use vtcode_commons::validation::NonEmptySlice;
///
/// let values = vec![10, 20];
/// let parsed = NonEmptySlice::from_slice(&values).expect("non-empty");
/// assert_eq!(parsed.first(), &10);
/// assert!(NonEmptySlice::<i32>::from_slice(&[]).is_none());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NonEmptySlice<'a, T> {
    /// First element; always present.
    first: &'a T,
    /// Remaining elements; possibly empty.
    rest: &'a [T],
}

impl<'a, T> NonEmptySlice<'a, T> {
    /// Parse a slice into a non-empty view, returning `None` when empty.
    ///
    /// This is the single boundary where the invariant is established.
    pub fn from_slice(slice: &'a [T]) -> Option<Self> {
        let (first, rest) = slice.split_first()?;
        Some(Self { first, rest })
    }

    /// Infallible access to the first element; no `Option` to re-check.
    #[must_use]
    pub const fn first(&self) -> &'a T {
        self.first
    }

    /// Borrow the tail after the first element; possibly empty.
    ///
    /// Useful for argv-style parsing where `first` is the program and
    /// `rest` are the arguments.
    #[must_use]
    pub const fn rest(&self) -> &'a [T] {
        self.rest
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_valid_origin_accepts_only_bare_web_origins() {
        for ok in ["http://localhost", "https://example.com", "http://127.0.0.1:3000"] {
            assert!(is_valid_origin(ok), "{ok}");
        }
        for bad in [
            "",
            "https://*.example.com",
            "https://example.com/",
            "https://example.com/path",
            "https://example.com?q=1",
            "https://example.com#frag",
            "https://user:pw@example.com",
            "ftp://example.com",
            " https://example.com",
            "https://exa mple.com",
        ] {
            assert!(!is_valid_origin(bad), "{bad}");
        }
    }

    #[test]
    fn secure_http_urls_require_tls_except_on_loopback() {
        for ok in [
            "https://example.com/mcp",
            "http://localhost:8080/mcp",
            "http://127.0.0.1:8080/mcp",
            "http://127.2.3.4:8080/mcp",
            "http://[::1]:8080/mcp",
        ] {
            assert!(validate_secure_http_url(ok, "endpoint").is_ok(), "{ok}");
        }
        for bad in [
            "http://example.com/mcp",
            "http://192.168.1.10/mcp",
            "https://user:password@example.com/mcp",
            "file:///tmp/mcp",
        ] {
            assert!(validate_secure_http_url(bad, "endpoint").is_err(), "{bad}");
        }
    }

    #[test]
    fn test_validate_non_empty() {
        assert!(validate_non_empty("test", "field").is_ok());
        assert!(validate_non_empty("", "field").is_err());
        assert!(validate_non_empty("   ", "field").is_err());
    }

    #[test]
    fn non_empty_string_accepts_valid() {
        let s = NonEmptyString::try_from("hello").unwrap();
        assert_eq!(s.as_str(), "hello");
        assert_eq!(s.len(), 5);
    }

    #[test]
    fn non_empty_string_rejects_empty() {
        assert!(NonEmptyString::try_from("").is_err());
        assert!(NonEmptyString::try_from("   ").is_err());
        assert!(NonEmptyString::try_from("\t\n").is_err());

        let error = NonEmptyString::try_from("").unwrap_err();
        assert_eq!(error, NonEmptyStringError::Empty);
        assert_eq!(error.to_string(), "string must be non-empty");
    }

    #[test]
    fn non_empty_string_from_owned() {
        let s = NonEmptyString::try_from("test".to_string()).unwrap();
        assert_eq!(s.into_inner(), "test");
    }

    #[test]
    fn non_empty_string_deref() {
        let s = NonEmptyString::try_from("hello").unwrap();
        assert!(s.starts_with("hel"));
        assert_eq!(&*s, "hello");
    }

    #[test]
    fn non_empty_string_serde_roundtrip_and_rejection() {
        let parsed = NonEmptyString::try_from("hello").unwrap();
        let json = serde_json::to_string(&parsed).unwrap();
        assert_eq!(json, "\"hello\"");
        let back: NonEmptyString = serde_json::from_str(&json).unwrap();
        assert_eq!(back, parsed);

        assert!(serde_json::from_str::<NonEmptyString>("\"\"").is_err());
        assert!(serde_json::from_str::<NonEmptyString>("\"   \"").is_err());
        let spaced: NonEmptyString = serde_json::from_str("\"  hello  \"").unwrap();
        assert_eq!(spaced.as_str(), "  hello  ");
    }

    #[test]
    fn non_empty_vec_preserves_order_asymmetric() {
        let forward = NonEmptyVec::from_vec(vec!["a", "b"]).unwrap();
        let backward = NonEmptyVec::from_vec(vec!["b", "a"]).unwrap();
        assert_eq!(forward.first(), &"a");
        assert_eq!(backward.first(), &"b");
        assert_ne!(forward, backward);
        assert_eq!(forward.into_vec(), vec!["a", "b"]);
        assert_eq!(backward.into_vec(), vec!["b", "a"]);
    }

    #[test]
    fn non_empty_vec_try_from_reports_typed_error() {
        let parsed = NonEmptyVec::try_from(vec![1, 2, 3]).unwrap();
        assert_eq!(parsed.first(), &1);
        let err = NonEmptyVec::<i32>::try_from(Vec::new()).unwrap_err();
        assert_eq!(err, EmptyCollectionError);
        assert_eq!(err.to_string(), "collection must contain at least one element");
    }
}
