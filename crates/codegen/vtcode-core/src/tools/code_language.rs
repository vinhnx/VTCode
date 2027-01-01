use std::path::Path;

use vtcode_commons::lexical::LanguageSyntax;

const RUST_SYNTAX: LanguageSyntax = LanguageSyntax {
    line_comments: &["//"],
    block_comments: &[("/*", "*/")],
    string_delimiters: &["\""],
};
const PYTHON_SYNTAX: LanguageSyntax = LanguageSyntax {
    line_comments: &["#"],
    block_comments: &[],
    string_delimiters: &["\"\"\"", "'", "\""],
};
const JAVA_SCRIPT_SYNTAX: LanguageSyntax = LanguageSyntax {
    line_comments: &["//"],
    block_comments: &[("/*", "*/")],
    string_delimiters: &["`", "\"", "'"],
};
const GO_SYNTAX: LanguageSyntax = LanguageSyntax {
    line_comments: &["//"],
    block_comments: &[("/*", "*/")],
    string_delimiters: &["`", "\""],
};
const CSHARP_SYNTAX: LanguageSyntax = LanguageSyntax {
    line_comments: &["//"],
    block_comments: &[("/*", "*/")],
    string_delimiters: &["@\"", "\""],
};
const RUBY_SYNTAX: LanguageSyntax = LanguageSyntax {
    line_comments: &["#"],
    block_comments: &[("=begin", "=end")],
    string_delimiters: &["\""],
};
const PHP_SYNTAX: LanguageSyntax = LanguageSyntax {
    line_comments: &["//", "#"],
    block_comments: &[("/*", "*/")],
    string_delimiters: &["\"", "'"],
};
const KOTLIN_SYNTAX: LanguageSyntax = LanguageSyntax {
    line_comments: &["//"],
    block_comments: &[("/*", "*/")],
    string_delimiters: &["\"\"\"", "\""],
};
const LUA_SYNTAX: LanguageSyntax = LanguageSyntax {
    line_comments: &["--"],
    block_comments: &[("--[[", "]]")],
    string_delimiters: &["\"", "'"],
};
const BASH_SYNTAX: LanguageSyntax = LanguageSyntax {
    line_comments: &["#"],
    block_comments: &[],
    string_delimiters: &["\"", "'"],
};
const SQL_SYNTAX: LanguageSyntax = LanguageSyntax {
    line_comments: &["--"],
    block_comments: &[("/*", "*/")],
    string_delimiters: &["'", "\""],
};
const ELIXIR_SYNTAX: LanguageSyntax = LanguageSyntax {
    line_comments: &["#"],
    block_comments: &[],
    string_delimiters: &["\"\"\"", "\"", "'"],
};
const ZIG_SYNTAX: LanguageSyntax = LanguageSyntax {
    line_comments: &["//"],
    block_comments: &[],
    string_delimiters: &["\""],
};
const HASKELL_SYNTAX: LanguageSyntax = LanguageSyntax {
    line_comments: &["--"],
    block_comments: &[("{-", "-}")],
    string_delimiters: &["\""],
};
/// No comment syntax is known, or the format has none.
const PLAIN_SYNTAX: LanguageSyntax = LanguageSyntax {
    line_comments: &[],
    block_comments: &[],
    string_delimiters: &["\""],
};

/// Declares every language once: its name, the other names a user may give it,
/// the file names it owns, and its comment and string syntax.
macro_rules! languages {
    ($($language:ident $name:literal [$($alias:literal),*] [$($glob:literal),*] $syntax:ident;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub(crate) enum CodeLanguage {
            $($language,)*
        }

        impl CodeLanguage {
            const ALL: &[Self] = &[$(Self::$language),*];

            pub(crate) fn as_str(self) -> &'static str {
                match self { $(Self::$language => $name,)* }
            }

            fn aliases(self) -> &'static [&'static str] {
                match self { $(Self::$language => &[$($alias),*],)* }
            }

            /// The file names of this language: `*` plus a suffix, or a whole name.
            pub(crate) fn path_globs(self) -> &'static [&'static str] {
                match self { $(Self::$language => &[$($glob),*],)* }
            }

            /// The comment and string syntax of this language.
            ///
            /// The lexical scanner uses this to tell an identifier occurrence apart
            /// from the same text inside a string literal or a comment.
            pub(crate) fn lexical_syntax(self) -> LanguageSyntax {
                match self { $(Self::$language => $syntax,)* }
            }
        }
    };
}

languages! {
    Rust "rust" ["rs"] ["*.rs"] RUST_SYNTAX;
    Python "python" ["py", "python3"] ["*.py", "*.py3", "*.pyi", "*.bzl"] PYTHON_SYNTAX;
    JavaScript "javascript" ["js", "jsx"] ["*.js", "*.jsx", "*.cjs", "*.mjs"] JAVA_SCRIPT_SYNTAX;
    TypeScript "typescript" ["ts"] ["*.ts", "*.cts", "*.mts"] JAVA_SCRIPT_SYNTAX;
    Tsx "tsx" [] ["*.tsx"] JAVA_SCRIPT_SYNTAX;
    Go "go" ["golang"] ["*.go"] GO_SYNTAX;
    Java "java" [] ["*.java"] RUST_SYNTAX;
    Markdown "md" ["markdown"] ["*.md", "*.mdx"] PLAIN_SYNTAX;
    C "c" [] ["*.c", "*.h"] RUST_SYNTAX;
    Cpp "cpp" ["cc", "c++", "cxx"] ["*.cpp", "*.cc", "*.cxx", "*.hpp", "*.hxx", "*.hh", "*.cu", "*.ino", "*.c++"] RUST_SYNTAX;
    Csharp "csharp" ["cs", "c#"] ["*.cs"] CSHARP_SYNTAX;
    Css "css" [] ["*.css"] PLAIN_SYNTAX;
    Html "html" ["htm"] ["*.html", "*.htm", "*.xhtml"] PLAIN_SYNTAX;
    Json "json" [] ["*.json", "*.jsonc"] PLAIN_SYNTAX;
    Yaml "yaml" ["yml"] ["*.yml", "*.yaml"] PLAIN_SYNTAX;
    Ruby "ruby" ["rb"] ["*.rb", "*.erb", "*.rbw", "*.gemspec"] RUBY_SYNTAX;
    Php "php" [] ["*.php"] PHP_SYNTAX;
    Kotlin "kotlin" ["kt"] ["*.kt", "*.kts", "*.ktm"] KOTLIN_SYNTAX;
    Swift "swift" [] ["*.swift"] KOTLIN_SYNTAX;
    Lua "lua" [] ["*.lua"] LUA_SYNTAX;
    Bash "bash" ["sh", "shell"] ["*.sh", "*.bash", "*.zsh", "*.bats", "*.ksh", "*.sh.in"] BASH_SYNTAX;
    Sql "sql" [] ["*.sql"] SQL_SYNTAX;
    Scala "scala" ["sc"] ["*.scala", "*.sc", "*.sbt"] KOTLIN_SYNTAX;
    Elixir "elixir" ["ex", "exs"] ["*.ex", "*.exs"] ELIXIR_SYNTAX;
    Dockerfile "dockerfile" ["docker"] ["Dockerfile", "dockerfile", "*.dockerfile"] BASH_SYNTAX;
    Toml "toml" [] ["*.toml"] PLAIN_SYNTAX;
    Hcl "hcl" ["terraform", "tf"] ["*.hcl", "*.tf", "*.tfvars"] BASH_SYNTAX;
    Dart "dart" [] ["*.dart"] KOTLIN_SYNTAX;
    Zig "zig" [] ["*.zig"] ZIG_SYNTAX;
    Protobuf "proto" ["protobuf"] ["*.proto"] PLAIN_SYNTAX;
    Haskell "haskell" ["hs"] ["*.hs"] HASKELL_SYNTAX;
    Nix "nix" [] ["*.nix"] BASH_SYNTAX;
    Solidity "solidity" ["sol"] ["*.sol"] KOTLIN_SYNTAX;
}

impl CodeLanguage {
    pub(crate) fn from_user_value(value: &str) -> Option<Self> {
        let value = value.trim().to_ascii_lowercase();
        Self::ALL
            .iter()
            .copied()
            .find(|language| language.as_str() == value || language.aliases().contains(&value.as_str()))
    }

    /// `extension` has no leading dot.
    pub(crate) fn from_extension(extension: &str) -> Option<Self> {
        let glob = format!("*.{}", extension.to_ascii_lowercase());
        Self::ALL
            .iter()
            .copied()
            .find(|language| language.path_globs().contains(&glob.as_str()))
    }

    pub(crate) fn from_path(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_str()?.to_ascii_lowercase();
        Self::ALL.iter().copied().find(|language| {
            language.path_globs().iter().any(|glob| match glob.strip_prefix('*') {
                // A name that is only the suffix, such as `.json`, is a hidden file.
                Some(suffix) => name.len() > suffix.len() && name.ends_with(suffix),
                None => name.eq_ignore_ascii_case(glob),
            })
        })
    }

    /// Whether this language supports usage classification.
    ///
    /// A usage is an exact identifier occurrence that is not the declaration
    /// of that symbol. Classifying one needs the language's declaration
    /// patterns, so a language without them cannot report usages and its hits
    /// stay text results.
    pub(crate) fn supports_usage_classification(self) -> bool {
        matches!(
            self,
            Self::Rust
                | Self::Python
                | Self::JavaScript
                | Self::TypeScript
                | Self::Tsx
                | Self::Go
                | Self::Java
                | Self::C
                | Self::Cpp
        )
    }
}

#[cfg(test)]
mod tests {
    use super::CodeLanguage;
    use std::path::Path;

    #[test]
    fn normalizes_common_language_aliases() {
        assert_eq!(CodeLanguage::from_user_value("rs"), Some(CodeLanguage::Rust));
        assert_eq!(CodeLanguage::from_user_value("python3"), Some(CodeLanguage::Python));
        assert_eq!(CodeLanguage::from_user_value("js"), Some(CodeLanguage::JavaScript));
        assert_eq!(CodeLanguage::from_user_value("jsx"), Some(CodeLanguage::JavaScript));
        assert_eq!(CodeLanguage::from_user_value("ts"), Some(CodeLanguage::TypeScript));
        assert_eq!(CodeLanguage::from_user_value("tsx"), Some(CodeLanguage::Tsx));
        assert_eq!(CodeLanguage::from_user_value("golang"), Some(CodeLanguage::Go));
        assert_eq!(CodeLanguage::from_user_value("java"), Some(CodeLanguage::Java));
        assert_eq!(CodeLanguage::from_user_value("md"), Some(CodeLanguage::Markdown));
        assert_eq!(CodeLanguage::from_user_value("markdown"), Some(CodeLanguage::Markdown));
    }

    #[test]
    fn infers_language_from_supported_file_paths() {
        assert_eq!(CodeLanguage::from_path(Path::new("src/lib.rs")), Some(CodeLanguage::Rust));
        assert_eq!(CodeLanguage::from_path(Path::new("tools/script.py")), Some(CodeLanguage::Python));
        assert_eq!(CodeLanguage::from_path(Path::new("tools/types.pyi")), Some(CodeLanguage::Python));
        assert_eq!(CodeLanguage::from_path(Path::new("web/app.js")), Some(CodeLanguage::JavaScript));
        assert_eq!(CodeLanguage::from_path(Path::new("web/app.jsx")), Some(CodeLanguage::JavaScript));
        assert_eq!(CodeLanguage::from_path(Path::new("web/app.mjs")), Some(CodeLanguage::JavaScript));
        assert_eq!(CodeLanguage::from_path(Path::new("web/app.ts")), Some(CodeLanguage::TypeScript));
        assert_eq!(CodeLanguage::from_path(Path::new("web/app.cts")), Some(CodeLanguage::TypeScript));
        assert_eq!(CodeLanguage::from_path(Path::new("web/app.tsx")), Some(CodeLanguage::Tsx));
        assert_eq!(CodeLanguage::from_path(Path::new("cmd/main.go")), Some(CodeLanguage::Go));
        assert_eq!(CodeLanguage::from_path(Path::new("src/Main.java")), Some(CodeLanguage::Java));
        assert_eq!(CodeLanguage::from_path(Path::new("docs/README.md")), Some(CodeLanguage::Markdown));
        assert_eq!(CodeLanguage::from_path(Path::new("docs/guide.mdx")), Some(CodeLanguage::Markdown));
    }

    #[test]
    fn rejects_unknown_language_values() {
        assert_eq!(CodeLanguage::from_user_value("mojo"), None);
    }

    #[test]
    fn normalizes_new_language_aliases() {
        assert_eq!(CodeLanguage::from_user_value("c"), Some(CodeLanguage::C));
        assert_eq!(CodeLanguage::from_user_value("cpp"), Some(CodeLanguage::Cpp));
        assert_eq!(CodeLanguage::from_user_value("cc"), Some(CodeLanguage::Cpp));
        assert_eq!(CodeLanguage::from_user_value("c++"), Some(CodeLanguage::Cpp));
        assert_eq!(CodeLanguage::from_user_value("cs"), Some(CodeLanguage::Csharp));
        assert_eq!(CodeLanguage::from_user_value("csharp"), Some(CodeLanguage::Csharp));
        assert_eq!(CodeLanguage::from_user_value("css"), Some(CodeLanguage::Css));
        assert_eq!(CodeLanguage::from_user_value("html"), Some(CodeLanguage::Html));
        assert_eq!(CodeLanguage::from_user_value("htm"), Some(CodeLanguage::Html));
        assert_eq!(CodeLanguage::from_user_value("json"), Some(CodeLanguage::Json));
        assert_eq!(CodeLanguage::from_user_value("yaml"), Some(CodeLanguage::Yaml));
        assert_eq!(CodeLanguage::from_user_value("yml"), Some(CodeLanguage::Yaml));
        assert_eq!(CodeLanguage::from_user_value("rb"), Some(CodeLanguage::Ruby));
        assert_eq!(CodeLanguage::from_user_value("ruby"), Some(CodeLanguage::Ruby));
        assert_eq!(CodeLanguage::from_user_value("php"), Some(CodeLanguage::Php));
        assert_eq!(CodeLanguage::from_user_value("kt"), Some(CodeLanguage::Kotlin));
        assert_eq!(CodeLanguage::from_user_value("kotlin"), Some(CodeLanguage::Kotlin));
        assert_eq!(CodeLanguage::from_user_value("swift"), Some(CodeLanguage::Swift));
        assert_eq!(CodeLanguage::from_user_value("lua"), Some(CodeLanguage::Lua));
        assert_eq!(CodeLanguage::from_user_value("bash"), Some(CodeLanguage::Bash));
        assert_eq!(CodeLanguage::from_user_value("sh"), Some(CodeLanguage::Bash));
        assert_eq!(CodeLanguage::from_user_value("shell"), Some(CodeLanguage::Bash));
        assert_eq!(CodeLanguage::from_user_value("sql"), Some(CodeLanguage::Sql));
        assert_eq!(CodeLanguage::from_user_value("scala"), Some(CodeLanguage::Scala));
        assert_eq!(CodeLanguage::from_user_value("elixir"), Some(CodeLanguage::Elixir));
        assert_eq!(CodeLanguage::from_user_value("ex"), Some(CodeLanguage::Elixir));
        assert_eq!(CodeLanguage::from_user_value("exs"), Some(CodeLanguage::Elixir));
    }

    #[test]
    fn infers_new_languages_from_file_paths() {
        assert_eq!(CodeLanguage::from_path(Path::new("src/main.c")), Some(CodeLanguage::C));
        assert_eq!(CodeLanguage::from_path(Path::new("src/main.h")), Some(CodeLanguage::C));
        assert_eq!(CodeLanguage::from_path(Path::new("src/main.cpp")), Some(CodeLanguage::Cpp));
        assert_eq!(CodeLanguage::from_path(Path::new("src/main.cc")), Some(CodeLanguage::Cpp));
        assert_eq!(CodeLanguage::from_path(Path::new("src/main.hpp")), Some(CodeLanguage::Cpp));
        assert_eq!(CodeLanguage::from_path(Path::new("src/Main.cs")), Some(CodeLanguage::Csharp));
        assert_eq!(CodeLanguage::from_path(Path::new("styles/main.css")), Some(CodeLanguage::Css));
        assert_eq!(CodeLanguage::from_path(Path::new("templates/index.html")), Some(CodeLanguage::Html));
        assert_eq!(CodeLanguage::from_path(Path::new("data/config.json")), Some(CodeLanguage::Json));
        assert_eq!(CodeLanguage::from_path(Path::new("config.yml")), Some(CodeLanguage::Yaml));
        assert_eq!(CodeLanguage::from_path(Path::new("config.yaml")), Some(CodeLanguage::Yaml));
        assert_eq!(CodeLanguage::from_path(Path::new("app/models/user.rb")), Some(CodeLanguage::Ruby));
        assert_eq!(CodeLanguage::from_path(Path::new("src/index.php")), Some(CodeLanguage::Php));
        assert_eq!(CodeLanguage::from_path(Path::new("src/Main.kt")), Some(CodeLanguage::Kotlin));
        assert_eq!(CodeLanguage::from_path(Path::new("ios/App.swift")), Some(CodeLanguage::Swift));
        assert_eq!(CodeLanguage::from_path(Path::new("scripts/init.lua")), Some(CodeLanguage::Lua));
        assert_eq!(CodeLanguage::from_path(Path::new("scripts/deploy.sh")), Some(CodeLanguage::Bash));
        assert_eq!(CodeLanguage::from_path(Path::new("migrations/001.sql")), Some(CodeLanguage::Sql));
        assert_eq!(CodeLanguage::from_path(Path::new("src/Main.scala")), Some(CodeLanguage::Scala));
        assert_eq!(CodeLanguage::from_path(Path::new("lib/app.ex")), Some(CodeLanguage::Elixir));
    }

    #[test]
    fn normalizes_dockerfile_toml_hcl_aliases() {
        assert_eq!(CodeLanguage::from_user_value("dockerfile"), Some(CodeLanguage::Dockerfile));
        assert_eq!(CodeLanguage::from_user_value("docker"), Some(CodeLanguage::Dockerfile));
        assert_eq!(CodeLanguage::from_user_value("toml"), Some(CodeLanguage::Toml));
        assert_eq!(CodeLanguage::from_user_value("hcl"), Some(CodeLanguage::Hcl));
        assert_eq!(CodeLanguage::from_user_value("terraform"), Some(CodeLanguage::Hcl));
        assert_eq!(CodeLanguage::from_user_value("tf"), Some(CodeLanguage::Hcl));
    }

    #[test]
    fn normalizes_dart_zig_protobuf_aliases() {
        assert_eq!(CodeLanguage::from_user_value("dart"), Some(CodeLanguage::Dart));
        assert_eq!(CodeLanguage::from_user_value("zig"), Some(CodeLanguage::Zig));
        assert_eq!(CodeLanguage::from_user_value("protobuf"), Some(CodeLanguage::Protobuf));
        assert_eq!(CodeLanguage::from_user_value("proto"), Some(CodeLanguage::Protobuf));
    }

    #[test]
    fn infers_dockerfile_toml_hcl_from_file_paths() {
        assert_eq!(CodeLanguage::from_path(Path::new("Dockerfile")), Some(CodeLanguage::Dockerfile));
        assert_eq!(CodeLanguage::from_path(Path::new("Cargo.toml")), Some(CodeLanguage::Toml));
        assert_eq!(CodeLanguage::from_path(Path::new("main.tf")), Some(CodeLanguage::Hcl));
        assert_eq!(CodeLanguage::from_path(Path::new("vars.tfvars")), Some(CodeLanguage::Hcl));
    }

    #[test]
    fn infers_dart_zig_protobuf_from_file_paths() {
        assert_eq!(CodeLanguage::from_path(Path::new("lib/main.dart")), Some(CodeLanguage::Dart));
        assert_eq!(CodeLanguage::from_path(Path::new("src/main.zig")), Some(CodeLanguage::Zig));
        assert_eq!(CodeLanguage::from_path(Path::new("proto/service.proto")), Some(CodeLanguage::Protobuf));
    }

    #[test]
    fn normalizes_haskell_nix_solidity_aliases() {
        assert_eq!(CodeLanguage::from_user_value("hs"), Some(CodeLanguage::Haskell));
        assert_eq!(CodeLanguage::from_user_value("haskell"), Some(CodeLanguage::Haskell));
        assert_eq!(CodeLanguage::from_user_value("nix"), Some(CodeLanguage::Nix));
        assert_eq!(CodeLanguage::from_user_value("solidity"), Some(CodeLanguage::Solidity));
        assert_eq!(CodeLanguage::from_user_value("sol"), Some(CodeLanguage::Solidity));
    }

    #[test]
    fn infers_haskell_nix_solidity_from_file_paths() {
        assert_eq!(CodeLanguage::from_path(Path::new("src/Main.hs")), Some(CodeLanguage::Haskell));
        assert_eq!(CodeLanguage::from_path(Path::new("default.nix")), Some(CodeLanguage::Nix));
        assert_eq!(CodeLanguage::from_path(Path::new("contracts/Token.sol")), Some(CodeLanguage::Solidity));
    }

    #[test]
    fn infers_newly_added_extensions_for_existing_languages() {
        // Python - bzl
        assert_eq!(CodeLanguage::from_path(Path::new("x.bzl")), Some(CodeLanguage::Python));
        // Cpp - cu, ino
        assert_eq!(CodeLanguage::from_path(Path::new("x.cu")), Some(CodeLanguage::Cpp));
        assert_eq!(CodeLanguage::from_path(Path::new("x.ino")), Some(CodeLanguage::Cpp));
        // Html - xhtml
        assert_eq!(CodeLanguage::from_path(Path::new("x.xhtml")), Some(CodeLanguage::Html));
        // Ruby - rbw, gemspec
        assert_eq!(CodeLanguage::from_path(Path::new("x.rbw")), Some(CodeLanguage::Ruby));
        assert_eq!(CodeLanguage::from_path(Path::new("x.gemspec")), Some(CodeLanguage::Ruby));
        // Kotlin - ktm
        assert_eq!(CodeLanguage::from_path(Path::new("x.ktm")), Some(CodeLanguage::Kotlin));
        // Bash - bats, ksh
        assert_eq!(CodeLanguage::from_path(Path::new("x.bats")), Some(CodeLanguage::Bash));
        assert_eq!(CodeLanguage::from_path(Path::new("x.ksh")), Some(CodeLanguage::Bash));
        // Scala - sbt
        assert_eq!(CodeLanguage::from_path(Path::new("x.sbt")), Some(CodeLanguage::Scala));
    }

    #[test]
    fn a_name_that_is_only_a_suffix_has_no_language() {
        assert_eq!(CodeLanguage::from_path(Path::new("web/.json")), None);
        assert_eq!(CodeLanguage::from_path(Path::new("web/a.JSON")), Some(CodeLanguage::Json));
        assert_eq!(CodeLanguage::from_path(Path::new("Makefile")), None);
        assert_eq!(CodeLanguage::from_extension("a/b.rs"), None);
        assert_eq!(CodeLanguage::from_extension("PYI"), Some(CodeLanguage::Python));
    }

    #[test]
    fn infers_compound_extensions_from_paths() {
        // sh.in -> Bash
        assert_eq!(CodeLanguage::from_path(Path::new("scripts/config.sh.in")), Some(CodeLanguage::Bash));
        // c++ -> Cpp
        assert_eq!(CodeLanguage::from_path(Path::new("src/main.c++")), Some(CodeLanguage::Cpp));
    }
}
