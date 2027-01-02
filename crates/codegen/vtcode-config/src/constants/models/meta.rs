//! Official Meta AI Muse models exposed by VT Code.

/// Meta Muse Spark 1.3.
pub(crate) const MUSE_SPARK_1_3: &str = "muse-spark-1.3";
/// Removed Meta Muse Spark 1.2 Contributor-tier variant; kept only as a
/// deprecated-remap source (see [`DEPRECATED_MODEL_REPLACEMENTS`]).
pub(crate) const MUSE_SPARK_1_2_CONTRIBUTOR: &str = "muse-spark-1.2-contributor";
/// Removed Meta Muse Spark 1.3 Contributor-tier variant; kept only as a
/// deprecated-remap source (see [`DEPRECATED_MODEL_REPLACEMENTS`]).
pub(crate) const MUSE_SPARK_1_3_CONTRIBUTOR: &str = "muse-spark-1.3-contributor";
/// Meta Muse Wonder 1.0.
pub(crate) const MUSE_WONDER_1_0: &str = "muse-wonder-1.0";
/// Meta Muse Wonder Full 1.0 (Muse Code subscription only).
pub(crate) const MUSE_WONDER_FULL_1_0: &str = "muse-wonder-full-1.0";
/// Meta Muse Ember 1.1.
pub(crate) const MUSE_EMBER_1_1: &str = "muse-ember-1.1";
/// Meta Muse Ember 1.0.
pub(crate) const MUSE_EMBER_1_0: &str = "muse-ember-1.0";

/// Default Meta AI model.
pub const DEFAULT_MODEL: &str = MUSE_SPARK_1_3;

/// Official Meta AI models supported by VT Code.
pub const SUPPORTED_MODELS: &[&str] = &[
    MUSE_SPARK_1_3,
    MUSE_WONDER_1_0,
    MUSE_WONDER_FULL_1_0,
    MUSE_EMBER_1_1,
    MUSE_EMBER_1_0,
];

/// Meta Muse models use always-on reasoning.
pub(crate) const REASONING_MODELS: &[&str] = SUPPORTED_MODELS;

/// Mapping of removed Meta Contributor-tier model IDs to their recommended
/// replacements.
///
/// Meta removed Muse Spark 1.2 Contributor and Muse Spark 1.3 Contributor
/// from the Meta Model API on December 16, 2026; requests to either ID fail
/// after the cutoff. The non-Contributor versions remain available, so both
/// IDs remap to [`MUSE_SPARK_1_3`]. IDs are kept out of [`SUPPORTED_MODELS`]
/// so existing configs get an actionable replacement error instead of a
/// silent Standard-pricing redirect.
const DEPRECATED_MODEL_REPLACEMENTS: &[(&str, &str, &str)] = &[
    (
        MUSE_SPARK_1_2_CONTRIBUTOR,
        MUSE_SPARK_1_3,
        "Muse Spark 1.2 Contributor was removed from the Meta Model API on December 16, 2026; use Muse Spark 1.3",
    ),
    (
        MUSE_SPARK_1_3_CONTRIBUTOR,
        MUSE_SPARK_1_3,
        "Muse Spark 1.3 Contributor was removed from the Meta Model API on December 16, 2026; use Muse Spark 1.3",
    ),
];

/// Returns the recommended replacement for a removed Meta Contributor-tier
/// model, if known.
///
/// Returns `Some((replacement_id, reason))` when the model is a known removed
/// Contributor ID, or `None` when it is either current or unrecognized.
#[must_use]
pub fn deprecated_model_replacement(model: &str) -> Option<(&'static str, &'static str)> {
    DEPRECATED_MODEL_REPLACEMENTS
        .iter()
        .find(|(deprecated, _, _)| *deprecated == model)
        .map(|(_, replacement, reason)| (*replacement, *reason))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contributor_models_map_to_muse_spark_1_3() {
        for deprecated in [MUSE_SPARK_1_2_CONTRIBUTOR, MUSE_SPARK_1_3_CONTRIBUTOR] {
            let (replacement, reason) =
                deprecated_model_replacement(deprecated).unwrap_or_else(|| panic!("{deprecated} should be deprecated"));
            assert_eq!(replacement, MUSE_SPARK_1_3, "replacement for {deprecated}");
            assert!(reason.contains("December 16, 2026"), "reason for {deprecated}: {reason}");
            assert!(
                !SUPPORTED_MODELS.contains(&deprecated),
                "deprecated model {deprecated} should not appear in SUPPORTED_MODELS"
            );
        }
    }

    #[test]
    fn current_and_unknown_models_have_no_replacement() {
        assert!(deprecated_model_replacement(MUSE_SPARK_1_3).is_none());
        assert!(deprecated_model_replacement("nonexistent-model").is_none());
        assert!(deprecated_model_replacement("").is_none());
    }

    #[test]
    fn replacement_targets_are_current_models() {
        for (_, replacement, _) in DEPRECATED_MODEL_REPLACEMENTS {
            assert!(
                SUPPORTED_MODELS.contains(replacement),
                "replacement target {replacement} must be in SUPPORTED_MODELS"
            );
            assert!(
                deprecated_model_replacement(replacement).is_none(),
                "replacement target {replacement} must not itself be deprecated"
            );
        }
    }
}
