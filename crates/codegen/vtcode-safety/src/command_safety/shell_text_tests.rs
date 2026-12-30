//! How shells read quotes, and which forms turn stored text into code. The
//! expectations were measured with bash 3.2, bash 5.3, zsh 5.9, and dash.

use super::*;

/// Quotes in expansions that hide nothing in any shell.
#[test]
fn nested_quotes_that_hide_nothing_are_allowed() {
    for script in [
        "echo \"${x:-\"$y\"}\"",
        "echo \"${x//'\"'/}\"",
        "echo ${x//'\"'/_}",
        "echo ${x:-'it is fine!'}",
        "echo \"${x:?\"must be set (see docs)\"}\"",
        "echo \"${1:-\"${2:-\"none\"}\"}\"",
        "echo \"$(( \"$x\" + 1 ))\"",
        "grep -E 'a$(b)' \"${dir:-\"$PWD\"}/f\"",
        // An operator or quoted substitution after the unusual quotes.
        "echo \"${x:-\"$y\"}\" | grep '$(z)'",
        "echo \"${1:-\"${2:-\"none\"}\"}\" '`z`' | cat",
        "echo \"${x:-don't}\"",
        "echo \"${x:-don't}\" '$(z)' | cat",
        "echo \"${x#\"$p\"}\" && awk '{print $(NF)}' f",
        "echo ${x:-'$(z)'} && ls",
        "echo ${x#'$(z)'} ${x%'`z`'} ${x/'$(z)'/_}",
        "echo ${x:-'a;b|c'} | cat",
        "echo $'it\\'s' '$(z)' | cat",
        "echo ${x:-(} '$(z)' | cat",
        "echo ${x:- # } '$(z)' | cat",
        "echo \"${x:-'\"; id; \"'}\"",
    ] {
        let raw = validate_command_safety(script);
        assert!(raw.is_ok(), "must allow {script:?}: {raw:?}");
        let explicit = validate_shell_script(script);
        assert!(explicit.is_ok(), "must allow {script:?}: {explicit:?}");
    }
}

/// Each of these runs `id` in at least one of the shells.
#[test]
fn quotes_that_one_shell_ignores_hide_nothing() {
    for script in [
        "echo \"${x:-'$(id)'}\"",
        "echo \"${x:+\"b\"'$(id)'}\"",
        "echo \"${x/a/'$(id)'}\"",
        "echo ${x:-\"'$(id)'\"}",
        "echo ${x:'$(id)'}",
        "echo $(('$(id)'))",
        "echo \"$(('$(id)'))\"",
        "(('$(id)'))",
        "echo \"$['$(id)']\"",
        "echo ${a['$(id)']}",
        "echo $a['$(id)']",
        "a['$(id)']=1",
        "a=(['$(id)']=1)",
        "echo $(( ${x:-'$(id)'} ))",
        "echo \"${x:-{\"'$(id)'\"}}\"",
        "echo \"${x#don't}\" 'y' \"$(id)\"",
        "echo $'a\\' $(id) ''",
        // Bash 3.2 reads a quoted pattern again when it holds a slash.
        "echo ${x/'${x/$(id)/}'/}",
        "echo ${x/'${x/'a' $(id) 'b'/}'/}",
        "echo $a[$'\\[`id`]'",
    ] {
        assert!(validate_shell_script(script).is_err(), "a shell runs the substitution in {script:?}");
        assert!(validate_command_safety(script).is_err(), "a shell runs the substitution in {script:?}");
    }
}

#[test]
fn a_script_split_differently_by_two_shells_is_rejected() {
    for script in [
        "echo \"${x:-'}\" ; id ; \"'}\"",
        "echo \"${x:-\"$\"'$(id)'}\"",
        "cat <<'P\\Y'\nid",
        "echo 'unclosed ; id",
    ] {
        assert!(validate_command_safety(script).is_err(), "must stay rejected: {script:?}");
    }
}

/// These options make a shell read the value of a variable as code.
#[test]
fn shell_options_that_run_values_are_rejected() {
    for script in [
        "setopt globsubst; ls $f",
        "setopt extendedglob GLOB__SUBST",
        "'setopt' glob'subst'",
        "builtin setopt glob_subst",
        "set -o globsubst",
        "set +o noglobsubst",
        "unsetopt no_glob_subst",
        "setopt -m 'glob*'",
        "setopt $o",
        "emulate -L zsh -o globsubst",
        "options[globsubst]=on",
        "options=(glob_subst on)",
        "typeset 'options[globsubst]=on'",
        ": ${options[globsubst]::=on}",
        "options[$o]=on",
        "zsh -o globsubst -c 'ls $f'",
        "zsh --glob-subst -c 'ls $f'",
        "zsh -c 'setopt globsubst; ls $f'",
        "eval 'setopt globsubst'",
        "setopt promptsubst; print -P $x",
        "setopt prompt_vars",
        "echo ${x@P}",
        "echo \"${x@P}\"",
        "PS4='$(id)'; set -x; ls",
        "PS4+='$(id)'; set -x; ls",
        "x='$(id)'; read PS4 <<< $x; set -x; ls",
        "setopt glob{subst,x}",
        "setopt {globsubst,nullglob}",
        "printf -v 'options[globsubst]' on",
        "read 'options[globsubst]' <<< on",
        "o=globsubst; options=($o on)",
        "o=glob; options+=(${o}subst on)",
        "set -A options globsubst on",
        "alias s='setopt globsubst'; eval s",
        "for o in globsubst; do setopt nullglob; done",
        "emulate zsh -c 'setopt globsubst; ls $f'",
        "emulate zsh -o nullglob -c 'rm -rf x'",
        "emulate sh -ec 'rm -rf x'",
    ] {
        assert!(validate_shell_script(script).is_err(), "the option turns values into code: {script:?}");
    }
    let argv = ["zsh", "-o", "globsubst", "-c", "ls $f"].map(str::to_owned);
    assert!(validate_command_argv(&argv).is_err());
    for script in [
        "setopt extendedglob nullglob",
        "unsetopt globsubst",
        "setopt noglobsubst",
        "set -euo pipefail",
        "set -- $args",
        "set +o noglob",
        "emulate -L zsh",
        "grep -rn globsubst src",
        "git log --grep 'glob_subst' | head",
        "emulate zsh -c 'ls'",
        "echo 'setopt globsubst'",
        "options=(a b); echo \"${options[@]}\"",
        "PS4='+ ${LINENO}: '; set -x; ls",
        "echo ${x@Q}",
    ] {
        let verdict = validate_shell_script(script);
        assert!(verdict.is_ok(), "must allow {script:?}: {verdict:?}");
    }
}

/// Bash evaluates a subscript wherever it reads a number or a variable name, so
/// `x='a[$(id)]'; echo $((x))` runs `id` although it is quoted.
#[test]
fn quoted_subscripts_that_hold_a_substitution_are_rejected() {
    for script in [
        "x='a[$(id)]'; echo $((x))",
        "x=\"a[\\$(id)]\"; echo $((x))",
        "x='a[`id`]'; [[ $x -eq 1 ]]",
        "x='a[b[$(id)]]'; echo ${!x}",
        "let 'x=a[$(id)]'",
        "unset 'a[$(id)]'",
        "printf -v 'a[$(id)]' 1",
        "declare 'a[$(id)]=1'",
        "declare -a a='($(id))'",
        "declare -a 'a=($(id))'",
        "x='$(id)'; y=\"a[$x]\"; echo $((y))",
    ] {
        assert!(validate_shell_script(script).is_err(), "bash runs the subscript in {script:?}");
    }
    for script in [
        "x='a[1]'; echo $((x))",
        "grep 'x[^`]*' f",
        "sed 's/a[$(]/b/' f",
        "awk '{print a[$1], $(NF)}' f",
        "echo 'use $(x)'",
        "cat > f.sh <<'EOF'\nx=${a[$(id)]}\nEOF\n",
    ] {
        let verdict = validate_shell_script(script);
        assert!(verdict.is_ok(), "must allow {script:?}: {verdict:?}");
    }
}

/// The grammar cannot parse these, but shells can, and they run `rm`.
#[test]
fn commands_after_text_the_grammar_rejects_are_checked() {
    for script in [
        "echo ${x+(}; rm -rf x",
        "echo ${a[} | rm -rf x",
        "echo $[${x/a/} | rm -rf x",
        "echo ${x:-(} && 'rm' $'-rf' x",
        "echo ${x+(}; echo 'a;b' | rm -rf x",
        "echo ${x+(}; if true; then rm -rf x; fi",
        "echo ${x+(}; { rm -rf x; }",
        "echo ${x+(}; (rm -rf x)",
        "echo ${x+(}; >f rm -rf x",
        "echo ${x+(}; 2>&1 rm -rf x",
        "echo ${x+(}\nrm -rf x",
        "echo ${x+(}; eval 'rm -rf x'",
        "echo ${x+(}; cat <<'E'\nb\nE\nrm -rf x",
    ] {
        assert!(validate_shell_script(script).is_err(), "a shell runs rm in {script:?}");
        assert!(validate_command_safety(script).is_err(), "a shell runs rm in {script:?}");
    }
    for script in [
        "echo ${x+(}; ls -la",
        "echo ${x:-(} | rm f",
        "echo ${x:-a;b}",
        "echo ${x:$y} | cat; ls",
        "echo ${x+(}; if [[ -n $x ]]; then ls; fi",
    ] {
        let verdict = validate_shell_script(script);
        assert!(verdict.is_ok(), "must allow {script:?}: {verdict:?}");
    }
}

/// `[` is a command, so an operator ends it. The grammar reads an expression.
#[test]
fn operators_inside_single_brackets_are_not_hidden() {
    for script in [
        "echo a; [ b | rm -rf x ]",
        "echo a; [ b || rm -rf x ]",
        "echo a; [ b & rm -rf x ]",
        "echo a; [ ! b || rm -rf x ]",
        "echo a\n[$@[ | rm -rf x]",
        "echo a; [ b > .git/config ]",
        "echo a; ((rm -rf x) )",
    ] {
        assert!(validate_shell_script(script).is_err(), "must reject {script:?}");
        // Approval and read-only checks use the strict parser.
        assert!(shell_parser::parse_shell_commands_tree_sitter(script).is_err(), "must not parse {script:?}");
    }
    for script in [
        "[ -f a ] || ls",
        "[ \"a|b\" = c ] && ls",
        "[ $((a | b)) -eq 1 ] && ls",
        "[[ a < b || c > d ]] && ls",
        "[ a ] > f",
        "((a < b)) && ls",
    ] {
        let verdict = validate_shell_script(script);
        assert!(verdict.is_ok(), "must allow {script:?}: {verdict:?}");
        assert!(shell_parser::parse_shell_commands_tree_sitter(script).is_ok(), "must parse {script:?}");
    }
}

/// The grammar reads these operators as part of a comment, an expansion, or a
/// string. Some shell ends the command there and runs `rm`.
#[test]
fn operators_that_the_grammar_misses_hide_no_command() {
    for script in [
        "echo }#; rm -rf x",
        "echo [ }#; rm -rf x;",
        "echo {}$${x/a/] | rm -rf x}]",
        "echo $'$a[}\\'\\'; rm -rf x && \\'",
        // A `#` after `)` is a comment only behind a subshell.
        "echo a=(b)#c | rm -rf x",
        "a=(b)#c | rm -rf x",
        "echo $((1))#c | rm -rf x",
        // The grammar joins a line that starts with a continuation.
        "echo a\n\\\nrm -rf x",
        "echo a > f\n\\\nrm -rf x",
        "export a=1\n\\\nrm -rf x",
        // Bash ends `$[` at any `]`.
        "echo $[${x:-] | rm -rf x; echo }]",
        "echo $((${x:]$a[\n))\nrm -rf x}",
        "echo && [\nrm -rf x ]",
        // Dash drops the character after `${x:`, so the first `}` ends it.
        "echo \"${x:${y}\" | rm -rf x; echo \"}\"",
        "echo \"${${y}\" | rm -rf x; echo \"}\"",
    ] {
        assert!(validate_shell_script(script).is_err(), "must reject {script:?}");
        assert!(validate_command_safety(script).is_err(), "must reject {script:?}");
        // The strict parser may only succeed if it reports the `rm`.
        let strict = shell_parser::parse_shell_commands_tree_sitter(script).unwrap_or_default();
        assert!(strict.is_empty() || strict.iter().any(|command| command[0] == "rm"), "hides rm: {strict:?}");
    }
    for script in [
        "ls # rm -rf x",
        "# rm -rf x\nls",
        "{ ls; } # rm -rf x",
        "ls;# rm -rf x",
        "echo a#b",
        "[[ $x =~ ^(a|b)$ ]] && ls",
        "case $x in a|b) ls;; *) pwd;; esac",
        "case $x in @(a|b)) ls;; esac",
        "echo $$; echo ${x:-a}",
        "ls 2>&1 | cat; ls &> f & ls >| g",
        "for f in a b; do\n  ls \"$f; x\"\ndone",
        "cat <<'EOF' | cat\na; b | c\nEOF\nls",
        "echo a \\\n  b; ls",
        "echo $((1))#c",
        "ls a \\\n\\\n  b\n\nls",
        "a=(\n  b\n  c\n)\nls",
        "echo \"${x:1:2}\" ${x:1} | cat; ls",
        "ls > f\nls",
        "[ a = b ]\nls",
        "a[${b[1]}]=1; ls",
        "echo $(( ${#a[1]} + (2) )); ls",
        "echo $(( ${x:-(1)} )); ls",
        "(ls) #c; rm -rf x",
    ] {
        let verdict = validate_shell_script(script);
        assert!(verdict.is_ok(), "must allow {script:?}: {verdict:?}");
        assert!(shell_parser::parse_shell_commands_tree_sitter(script).is_ok(), "must parse {script:?}");
    }
}

#[test]
fn a_live_substitution_keeps_its_own_error() {
    for script in ["x=$(id)", "x[1]=$(id)", "local a=\"$(id)\""] {
        for verdict in [validate_command_safety(script), validate_shell_script(script)] {
            let error = verdict.expect_err("a live substitution is rejected").to_string();
            assert!(error.starts_with("Command injection pattern detected"), "{script:?}: {error}");
        }
    }
}
