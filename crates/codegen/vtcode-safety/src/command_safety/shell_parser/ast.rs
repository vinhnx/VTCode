//! Bash AST access owned by `vtcode-safety`.
//!
//! The bash grammar is a security boundary, so `tree-sitter` and
//! `tree-sitter-bash` live only in this crate. Callers outside
//! `vtcode-safety` use the [`BashTree`] / [`BashNode`] wrappers instead of
//! raw tree-sitter types, which keeps the grammar dependency out of
//! `vtcode-core` and makes every AST consumer fail closed by construction:
//! a parse failure is an `Err`, never a partially-valid tree.
//!
//! The wrappers deliberately expose only what the shell-classification and
//! redirection-validation call sites need. Anything richer (arbitrary node
//! kinds, byte offsets) is not part of the contract, so the surface cannot
//! grow into a general-purpose AST API.

use super::live_text::{LiveText, readings, scan};
use std::num::NonZeroUsize;
use std::ops::ControlFlow;
use std::sync::Mutex;
use std::sync::OnceLock;

use lru::LruCache;
use rustc_hash::FxBuildHasher;

/// Upper bound on cached parsed bash trees.
const SHELL_TREE_CACHE_CAPACITY: usize = 256;

/// Process-wide LRU of parsed bash trees keyed by source text.
///
/// Command classification parses the *same* static script several times per
/// validation: `contains_dynamic_find_syntax` (command extraction),
/// `validate_redirection_paths` (AST walk), and `parse_shell_commands`
/// (command extraction again) each run the grammar independently. A single
/// `tree_sitter::Tree` is a cheap refcounted handle (`Clone` bumps a refcount,
/// not a re-parse), so parsing once and sharing the tree across every pass
/// removes N-1 tree-sitter runs per command — the same "compute the
/// representation once" shape that unblocked the symbol-interner storm in the
/// clippy `nonstandard_macro_braces` fix. The tree is a pure function of the
/// source text, so caching cannot change any safety verdict; the cache only
/// ever returns the exact grammar output for the exact input.
static SHELL_TREE_CACHE: OnceLock<Mutex<LruCache<String, tree_sitter::Tree, FxBuildHasher>>> = OnceLock::new();

/// Returns the shared parsed-tree cache, initializing it on first use.
///
/// A poisoned lock is recovered rather than propagated: a stale cache entry is
/// a pure performance concern and must never turn into a fail-open safety path
/// or a hard error on an otherwise classifiable command.
fn shell_tree_cache() -> &'static Mutex<LruCache<String, tree_sitter::Tree, FxBuildHasher>> {
    SHELL_TREE_CACHE.get_or_init(|| {
        let capacity = NonZeroUsize::new(SHELL_TREE_CACHE_CAPACITY).unwrap_or(NonZeroUsize::MIN);
        Mutex::new(LruCache::with_hasher(capacity, FxBuildHasher))
    })
}

/// A parsed bash script together with the source text it was parsed from.
///
/// Owning the source alongside the tree keeps every [`BashNode::text`] result
/// a borrow of the same buffer, so AST consumers cannot accidentally read
/// text from a different script.
#[derive(Debug, Clone)]
pub struct BashTree<'a> {
    tree: tree_sitter::Tree,
    source: &'a str,
}

impl<'a> BashTree<'a> {
    /// Parses `script` into a bash AST.
    ///
    /// Returns `Err` when the grammar cannot be loaded or the script cannot be
    /// parsed at all. A script that parses *with* syntax errors still yields a
    /// tree; callers that must reject malformed input check
    /// [`BashTree::has_error`].
    pub fn parse(script: &'a str) -> Result<Self, String> {
        let (tree, _) = parse_bash_tree(script)?;
        Ok(Self { tree, source: script })
    }

    /// Returns the root node of the parsed script.
    #[must_use]
    pub fn root(&self) -> BashNode<'_> {
        BashNode { node: self.tree.root_node(), source: self.source }
    }

    /// Whether the tree does not say what a shell would run: the grammar
    /// reported a syntax error, or it misread an operator or a comment.
    ///
    /// Tree-sitter applies error recovery instead of failing, so malformed
    /// scripts parse into a tree whose error nodes must be rejected explicitly.
    #[must_use]
    pub fn has_error(&self) -> bool {
        self.tree.root_node().has_error()
            || self.misses_operator()
            || (self.source.contains('[') && misreads_test_operator(self.root()))
    }

    /// Whether some shell ends a command at a byte that is no operator in the
    /// tree, as at the `;` in `echo }#; ls`, where the grammar sees a comment.
    fn misses_operator(&self) -> bool {
        self.source.contains([';', '|', '&', '\n'])
            && readings(self.source).into_iter().any(|reading| {
                let mut missed = false;
                let _end = scan(self.source, reading, |event| {
                    missed = match event {
                        LiveText::Operator(at) => self.is_inside_word(at),
                        // An unclear `#`, `)`, or `]` is a comment or an end to
                        // one of the two parsers.
                        // `has_misread_heredoc_delimiter` covers heredocs.
                        LiveText::Ambiguous(at) => {
                            let text = &self.source[at..];
                            text.starts_with(['#', ')', ']'])
                                && !self.source[..at].ends_with('\n')
                                && text.contains([';', '|', '&', '\n'])
                        }
                        _ => false,
                    };
                    if missed {
                        ControlFlow::Break(())
                    } else {
                        ControlFlow::Continue(())
                    }
                });
                missed
            })
    }

    /// Whether the operator at `at` lies inside a word or command of the tree.
    fn is_inside_word(&self, at: usize) -> bool {
        let mut node = self.tree.root_node().descendant_for_byte_range(at, at + 1);
        // A named leaf is text, and only patterns hold operators of their own.
        if node.is_some_and(|leaf| {
            leaf.child_count() == 0 && leaf.is_named() && !matches!(leaf.kind(), "regex" | "extglob_pattern")
        }) {
            return true;
        }
        // A newline ends a command, but the grammar goes on if the next line
        // starts with a backslash and newline.
        if self.source[at..].starts_with('\n')
            && node.is_some_and(|node| {
                matches!(
                    node.kind(),
                    "command" | "declaration_command" | "unset_command" | "redirected_statement" | "file_redirect"
                )
            })
        {
            return true;
        }
        while let Some(outer) = node {
            // A newline also ends the command `[`.
            let is_open_test = outer.kind() == "test_command"
                && self.source[at..].starts_with('\n')
                && !self.source[outer.start_byte()..].starts_with("[[")
                && self.source[outer.start_byte()..].starts_with('[');
            if is_open_test || matches!(outer.kind(), "string" | "expansion") {
                return true;
            }
            node = outer.parent();
        }
        false
    }
}

/// A node in a parsed bash script.
#[derive(Debug, Clone, Copy)]
pub struct BashNode<'a> {
    node: tree_sitter::Node<'a>,
    source: &'a str,
}

impl<'a> BashNode<'a> {
    /// The grammar's node kind, such as `command`, `word`, or `file_redirect`.
    #[must_use]
    pub fn kind(&self) -> &'a str {
        self.node.kind()
    }

    /// The source text covered by this node.
    ///
    /// Returns an empty string when the node's span is not valid UTF-8, which
    /// keeps AST walks total instead of panicking on malformed input.
    #[must_use]
    pub fn text(&self) -> &'a str {
        self.node.utf8_text(self.source.as_bytes()).unwrap_or("")
    }

    /// The byte offset where this node starts in the source text.
    #[must_use]
    pub fn start_byte(&self) -> usize {
        self.node.start_byte()
    }

    /// Whether the grammar considers this node named.
    ///
    /// Anonymous nodes carry punctuation (`&&`, `|`, `;`), so a walk that must
    /// reason about structure rather than operators checks this first.
    #[must_use]
    pub fn is_named(&self) -> bool {
        self.node.is_named()
    }

    /// Returns the child bound to `field`, such as a command's `name`.
    #[must_use]
    pub fn field(&self, field: &str) -> Option<Self> {
        self.node
            .child_by_field_name(field)
            .map(|node| Self { node, source: self.source })
    }

    /// Returns every child node, named and anonymous.
    #[must_use]
    pub fn children(&self) -> Vec<Self> {
        let mut cursor = self.node.walk();
        self.node
            .children(&mut cursor)
            .map(|node| Self { node, source: self.source })
            .collect()
    }

    /// Returns every named child node.
    #[must_use]
    pub fn named_children(&self) -> Vec<Self> {
        let mut cursor = self.node.walk();
        self.node
            .named_children(&mut cursor)
            .map(|node| Self { node, source: self.source })
            .collect()
    }

    /// Returns every child node bound to `field`.
    ///
    /// A node can bind the same field more than once, so this returns a list
    /// rather than a single node.
    #[must_use]
    pub fn field_children(&self, field: &str) -> Vec<Self> {
        let mut cursor = self.node.walk();
        self.node
            .children_by_field_name(field, &mut cursor)
            .map(|node| Self { node, source: self.source })
            .collect()
    }
}

/// Whether a `[ … ]` below `root` holds an operator. The grammar reads
/// `[ a | b ]` as one expression, but `[` is a command and `b` runs.
fn misreads_test_operator(root: BashNode<'_>) -> bool {
    // Each node with whether it is part of a `[ … ]` expression.
    let mut pending = vec![(root, false)];
    while let Some((node, in_test)) = pending.pop() {
        if in_test && matches!(node.kind(), "|" | "||" | "&" | "&&" | ";" | "<" | ">") {
            return true;
        }
        let starts_test = node.kind() == "test_command" && !node.text().starts_with("[[");
        let in_test = starts_test || (in_test && node.kind().ends_with("_expression"));
        pending.extend(node.children().into_iter().map(|child| (child, in_test)));
    }
    false
}

/// Parses `script` into a tree-sitter bash tree, reusing the cached tree when
/// the exact source text was parsed before.
///
/// Returns the tree together with whether the grammar reported a syntax error,
/// so callers keep their original `has_error` semantics. Tree-sitter applies
/// error recovery instead of returning `None`, so the split between "did not
/// parse at all" (`Err`) and "parsed with errors" (`Ok((.., true))`) is
/// preserved for callers that must fail closed on malformed input.
pub(crate) fn parse_bash_tree(script: &str) -> Result<(tree_sitter::Tree, bool), String> {
    if let Some(tree) = {
        let mut cache = shell_tree_cache().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        cache.get(script).cloned()
    } {
        let has_error = tree.root_node().has_error();
        return Ok((tree, has_error));
    }

    let (tree, has_error) = {
        if scanner_crash_shape(script) {
            return Err("shell script rejected by the Bash scanner compatibility guard".to_string());
        }
        let parser_guard = get_bash_parser()?;
        let mut parser = parser_guard.lock().map_err(|e| format!("Failed to lock parser: {e}"))?;
        let tree = parser.parse(script, None).ok_or_else(|| "Failed to parse script".to_string())?;
        if script.contains("<<") && has_misread_heredoc_delimiter(BashNode { node: tree.root_node(), source: script }) {
            return Err("heredoc delimiter needs a plain word without escapes or partial quotes".to_string());
        }
        let has_error = tree.root_node().has_error();
        (tree, has_error)
    };

    let mut cache = shell_tree_cache().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    drop(cache.put(script.to_string(), tree.clone()));
    Ok((tree, has_error))
}

/// Whether a heredoc delimiter is written so that the grammar and Bash may
/// disagree about where the body ends.
///
/// The grammar's scanner drops a backslash that Bash keeps inside quotes, so
/// `<<'P\Y'` ends the body at a different line and live commands after the real
/// end are read as heredoc text. Only a bare word, one fully quoted word, and
/// the `\WORD` form are read alike by both.
fn has_misread_heredoc_delimiter(node: BashNode<'_>) -> bool {
    if node.kind() == "heredoc_start" {
        let text = node.text();
        let word = ['\'', '"']
            .iter()
            .find_map(|quote| text.strip_prefix(*quote)?.strip_suffix(*quote))
            .or_else(|| text.strip_prefix('\\'))
            .unwrap_or(text);
        let is_plain = !word.is_empty()
            && !word.contains(|character: char| character.is_whitespace() || "\\'\"$`".contains(character));
        let end = node.start_byte() + text.len();
        let is_whole_word = node.source.get(end..).is_some_and(|rest| {
            rest.chars()
                .next()
                .is_none_or(|character| character.is_whitespace() || ";&|<>()".contains(character))
        });
        return !(is_plain && is_whole_word);
    }
    node.children().into_iter().any(has_misread_heredoc_delimiter)
}

/// Whether `script` has the shape that crashes the Bash external scanner.
///
/// Upstream tree-sitter-bash #337: the scanner SIGSEGVs when a `{` is followed
/// anywhere later in the input by a 4-byte UTF-8 lead byte (0xF0..=0xF7), such
/// as `{` + U+2FA8E. That kills the whole process instead of returning an
/// error. The check sits at the parser boundary so every AST consumer gets an
/// ordinary error.
fn scanner_crash_shape(script: &str) -> bool {
    let mut saw_open_brace = false;
    for byte in script.as_bytes() {
        match byte {
            b'{' => saw_open_brace = true,
            0xF0..=0xF7 if saw_open_brace => return true,
            _ => {}
        }
    }
    false
}

/// Grammar oracle for command substitution: whether the bash grammar finds a
/// `command_substitution` node (`$(...)`, backticks, `` $`...` ``) in `script`.
///
/// Returns `None` when the script cannot be parsed (including the #337
/// scanner-crash shape) or parses with syntax errors: tree-sitter applies
/// error recovery, so a partial tree is not a reliable oracle, and malformed
/// input stays the hand scanner's fail-closed responsibility. Arithmetic
/// `$((...))`/`$[...]` parses as `arithmetic_expansion`, never as
/// substitution, matching the scanner's `$( (` exclusion.
///
/// Test-only: it pins the preflight scanner to the grammar without growing
/// the shipped AST surface (see the module docs).
#[cfg(test)]
pub(crate) fn bash_grammar_has_command_substitution(script: &str) -> Option<bool> {
    let parsed = BashTree::parse(script).ok()?;
    if parsed.has_error() {
        return None;
    }
    Some(tree_contains_kind(parsed.root(), "command_substitution"))
}

/// Whether `node` or any descendant has the given kind.
pub(super) fn tree_contains_kind(node: BashNode<'_>, kind: &str) -> bool {
    node.kind() == kind || node.children().into_iter().any(|child| tree_contains_kind(child, kind))
}

/// Lazy-initialized tree-sitter bash parser (wrapped in Mutex for mutation)
static BASH_PARSER: OnceLock<Result<Mutex<tree_sitter::Parser>, String>> = OnceLock::new();

/// Gets or initializes the bash parser
fn get_bash_parser() -> Result<&'static Mutex<tree_sitter::Parser>, String> {
    BASH_PARSER
        .get_or_init(|| {
            let mut parser = tree_sitter::Parser::new();
            let lang: tree_sitter::Language = tree_sitter_bash::LANGUAGE.into();
            parser
                .set_language(&lang)
                .map_err(|e| format!("Failed to load bash grammar: {e}"))?;
            Ok(Mutex::new(parser))
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// Ensures the bash tree-sitter parser is initialized.
pub fn prewarm_bash_parser() -> Result<(), String> {
    let _ = get_bash_parser()?;
    Ok(())
}

#[cfg(test)]
mod guard_tests {
    use super::scanner_crash_shape;

    #[test]
    fn scanner_crash_shape_matches_issue_337_shape() {
        assert!(scanner_crash_shape("{\u{2FA8E}"));
        assert!(scanner_crash_shape("echo {a}\u{1F574}"));
        assert!(scanner_crash_shape("{x} \u{1F847}"));
        // No brace before the 4-byte lead: safe for the scanner.
        assert!(!scanner_crash_shape("\u{2FA8E}{"));
        // No 4-byte lead at all.
        assert!(!scanner_crash_shape("{hello}"));
        // 3-byte and 2-byte leads do not trigger the upstream crash.
        assert!(!scanner_crash_shape("{\u{CAF}\u{9bf}"));
    }
}
