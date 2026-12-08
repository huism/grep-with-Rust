use std::io::Write;
use std::os::unix::process::CommandExt;
use std::process::{Command, Output, Stdio};

fn run(program: &str, args: &[&str], input: &[u8]) -> Output {
    run_in_locale(program, args, input, "C")
}

fn run_in_locale(program: &str, args: &[&str], input: &[u8], locale: &str) -> Output {
    run_with_env(program, args, input, locale, &[])
}

fn run_with_env(
    program: &str,
    args: &[&str],
    input: &[u8],
    locale: &str,
    settings: &[(&str, &str)],
) -> Output {
    let mut child = Command::new(program)
        .arg0("rgrep")
        .args(args)
        .env("LC_ALL", locale)
        .env_remove("POSIXLY_CORRECT")
        .env_remove("GREP_COLOR")
        .env_remove("GREP_COLORS")
        .envs(settings.iter().copied())
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Err(error) = child.stdin.take().unwrap().write_all(input) {
        // An invalid command can exit before reading any piped input.
        assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe);
    }
    child.wait_with_output().unwrap()
}

#[track_caller]
fn compare(args: &[&str], input: &[u8], status: i32) {
    // 让两个程序使用相同的调用名，这样诊断也能逐字节对照。
    let expected = run("/usr/bin/grep", args, input);
    let actual = run(env!("CARGO_BIN_EXE_rgrep"), args, input);
    assert_eq!(expected.status.code(), Some(status), "{args:?}");
    assert_eq!(actual.status.code(), Some(status), "{args:?}");
    assert_eq!(actual.stdout, expected.stdout, "stdout for {args:?}");
    assert_eq!(actual.stderr, expected.stderr, "stderr for {args:?}");
}

#[test]
fn plain_text_from_stdin_or_file() {
    compare(&["Rust"], b"Rust\nrust\nlearn Rust", 0);
    compare(&["Rust", "-"], b"Rust\r\nx\n", 0);
    compare(&["Rust", "tests/gnu_data/lines.txt"], b"", 0);
    compare(&["missing"], b"Rust\n", 1);
}

#[test]
fn fixed_strings_and_multiple_patterns() {
    compare(&["--fixed-strings", "[ok]"], b"o\n[ok]\n", 0);
    compare(&["-F", "one\ntwo"], b"two\nnone\nthree\n", 0);
    compare(&["--", "-x"], b"left-x\nx\n", 0);
    compare(&["锈"], "铁锈\n钢\n".as_bytes(), 0);
}

#[test]
fn empty_inputs_and_patterns() {
    compare(&[""], b"", 1);
    compare(&[""], b"\n\nlast", 0);
    compare(&["-F", "one\n"], b"two\n", 0);
}

#[test]
fn missing_file() {
    compare(&["Rust", "tests/gnu_data/no-such-file"], b"", 2);
}

#[test]
fn line_numbers_follow_input_lines() {
    compare(&["-n", "yes"], b"no\nyes\n\nno\nyes", 0);
    compare(&["--line-number", ""], b"\n\nlast", 0);
    compare(&["-n", "missing", "-"], b"x\n", 1);
}

#[test]
fn numbering_with_fixed_strings() {
    compare(&["-Fn", "."], b"abc\n.\n", 0);
    compare(&["-nF", "[ok]"], b"skip\n[ok]", 0);
    compare(
        &["--fixed-strings", "--line-number", "a\nb"],
        b"b\nc\na\n",
        0,
    );
}

#[test]
fn line_numbers_in_file() {
    compare(&["-n", "Rust", "tests/gnu_data/lines.txt"], b"", 0);
    compare(&["Rust", "tests/gnu_data/lines.txt", "-n"], b"", 0);
}

#[test]
fn inverted_selection_uses_nonmatching_lines_for_exit_status() {
    compare(&["-v", "match"], b"match\nskip\n", 0);
    compare(&["--invert-match", "match"], b"match\n", 1);
    compare(&["-vv", "match"], b"match\nskip\n", 0);
    compare(&["-v", "match"], b"", 1);
    compare(&["-v", ""], b"match\n\n", 1);
    compare(&["-v", "match", "tests/gnu_data/no-such-file"], b"", 2);
}

#[test]
fn inverted_selection_combines_with_line_numbers_and_fixed_strings() {
    compare(&["-vn", "Rust", "tests/gnu_data/lines.txt"], b"", 0);
    compare(&["-nFv", "[ok]\nx", "-"], b"x\n[ok]\n\nlast", 0);
}

#[test]
fn counts_selected_lines() {
    compare(&["-c", "Rust", "tests/gnu_data/lines.txt"], b"", 0);
    compare(&["--count", "x"], b"x x\nx\nno", 0);
    compare(&["-c", "x"], b"", 1);
    compare(&["-cn", "x"], b"y\n", 1);
    compare(&["-cnv", "x"], b"x\ny\n\nz", 0);
    compare(&["-c", "x", "tests/gnu_data/no-such-file"], b"", 2);
}

#[test]
fn searches_files_in_order_and_restarts_line_numbers() {
    let file = "tests/gnu_data/lines.txt";
    compare(&["-n", "Rust", file, "-", file, "-"], b"\nRust\n", 0);
    compare(&["-c", "Rust", file, "-", "-"], b"Rust\n", 0);
    compare(&["-c", "missing", file, "-"], b"Rust\n", 1);
}

#[test]
fn reports_input_errors_and_continues_with_other_files() {
    let file = "tests/gnu_data/lines.txt";
    let missing = "tests/gnu_data/no-such-file";
    compare(&["Rust", missing, file, missing], b"", 2);
    compare(&["-c", "Rust", "tests/data", file], b"", 2);
}

#[test]
fn forces_filename_prefix_for_a_single_input() {
    compare(&["-Hn", "Rust", "tests/gnu_data/lines.txt"], b"", 0);
    compare(&["--with-filename", "-c", "x"], b"y\n", 1);
}

#[test]
fn hides_filename_prefix_and_honors_last_override() {
    let file = "tests/gnu_data/lines.txt";
    compare(&["--no-filename", "-cn", "Rust", file, "-"], b"Rust\n", 0);
    compare(&["-Hh", "Rust", file], b"", 0);
    compare(&["-hH", "Rust", file], b"", 0);
}

#[test]
fn names_standard_input_with_a_custom_label() {
    let file = "tests/gnu_data/lines.txt";
    compare(&["--label=pipe:in", "-n", "Rust", "-", file], b"Rust\n", 0);
    compare(&["--label", "", "-Hc", "x"], b"x\n", 0);
    compare(&["--label=pipe", "x"], b"x\n", 0);
    compare(&["--label=first", "--label=last", "-H", "x"], b"x\n", 0);
}

#[test]
fn lists_each_input_with_a_selected_line() {
    let file = "tests/gnu_data/lines.txt";
    compare(&["-clnh", "Rust", file, "-"], b"x\nRust\nRust\n", 0);
    compare(&["--files-with-matches", "--label=pipe", "x"], b"x\n", 0);
    compare(&["-l", "missing", file], b"", 1);
    compare(
        &["-lv", "Rust", file, "tests/gnu_data/no-such-file"],
        b"",
        2,
    );
}

#[test]
fn lists_inputs_without_selection_but_status_still_depends_on_selection() {
    let file = "tests/gnu_data/lines.txt";
    compare(&["--files-without-match", "Rust", file, "-"], b"none\n", 0);
    compare(&["-Lch", "missing", file, "-"], b"none\n", 1);
    compare(&["-lL", "Rust", file], b"", 0);
    compare(&["-Ll", "Rust", file], b"", 0);
    compare(&["-L", "x", "tests/data"], b"", 2);
}

#[test]
fn quiet_stops_after_selection_and_preserves_prior_diagnostics() {
    let file = "tests/gnu_data/lines.txt";
    let missing = "tests/gnu_data/no-such-file";
    compare(
        &["-qcl", "Rust", missing, file, "tests/gnu_data/also-missing"],
        b"",
        0,
    );
    compare(&["--silent", "-L", "missing", file], b"", 1);
    compare(&["--quiet", "missing", missing, file], b"", 2);
    compare(&["-q", "Rust"], b"Rust\n", 0);
}

#[test]
fn no_messages_suppresses_file_diagnostics_only() {
    let file = "tests/gnu_data/lines.txt";
    let missing = "tests/gnu_data/no-such-file";
    compare(&["-s", "Rust", missing, file], b"", 2);
    compare(&["--no-messages", "-L", "x", "tests/data"], b"", 2);
    compare(&["-sq", "Rust", missing, file], b"", 0);
}

#[test]
fn limits_selected_lines_per_input() {
    let file = "tests/gnu_data/lines.txt";
    compare(&["-nm1", "Rust", file, file], b"", 0);
    compare(&["--max-count", "1", "-cv", "x"], b"x\ny\nz", 0);
    compare(
        &["--max-count=0", "-c", "x", "tests/gnu_data/no-such-file"],
        b"",
        1,
    );
    compare(&["-m0", "["], b"", 1);
    compare(&["-m-2", "x"], b"x\nx\n", 0);
    compare(&["-m999999999999999999999", "x"], b"x\nx\n", 0);
    compare(&["-m1", "x", "-", "-"], b"x\nx\n", 0);
    compare(&["-m", "x1", "x"], b"", 2);
}

#[test]
fn max_count_restores_redirected_file_position_after_selected_line() {
    use std::fs::File;
    use std::io::Read;

    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/gnu_data/lines.txt");
    let run = |program| {
        let mut file = File::open(path).unwrap();
        let result = Command::new(program)
            .args(["-m1", "Rust"])
            .env("LC_ALL", "C")
            .stdin(file.try_clone().unwrap())
            .output()
            .unwrap();
        assert!(result.status.success());
        let mut remaining = Vec::new();
        file.read_to_end(&mut remaining).unwrap();
        (result.stdout, result.stderr, remaining)
    };
    assert_eq!(run(env!("CARGO_BIN_EXE_rgrep")), run("/usr/bin/grep"));
}

#[test]
fn accepts_repeated_explicit_patterns() {
    let file = "tests/gnu_data/lines.txt";
    compare(&["-neRust", "--regexp", "小写", file], b"", 0);
    compare(
        &["-F", "--regexp=--option", "-e", "[ok]"],
        b"--option\nskip\n[ok]",
        0,
    );
    compare(&["-vea\nb", "--regexp=c"], b"a\nb\nc\nd\n", 0);
    compare(&["--regexp=", "-v"], b"x\n", 1);
    compare(&["-e", "--", file], b"", 1);
    compare(&["-e"], b"", 2);
}

#[test]
fn searches_with_patterns_read_from_files() {
    let patterns = "tests/gnu_data/patterns.txt";
    let file = "tests/gnu_data/lines.txt";
    let missing = "tests/gnu_data/no-such-file";
    compare(&["-Fnf", patterns, "-e", "小写", file], b"", 0);
    compare(
        &["-F", "--file=tests/gnu_data/patterns.txt"],
        b"none\nneedle\n[ok]",
        0,
    );
    compare(&["-v", "--file", "/dev/null"], b"all\n", 0);
    compare(&["-f", "/dev/null"], b"none\n", 1);
    compare(&["-sf", missing], b"", 2);
    compare(&["-m0", "-f", missing], b"", 2);
}

#[test]
fn reads_patterns_from_standard_input_before_searching_files() {
    let file = "tests/gnu_data/lines.txt";
    compare(&["-Fnf-", file], b"Rust\n", 0);
    compare(&["-Fnf-", file], b"\n", 0);
    compare(&["-Ff-", file], b"missing\n", 1);
    compare(&["-Ff-", "-"], b"Rust\n", 1);
}

#[test]
fn basic_regex_anchors_and_dots() {
    compare(&["^R.st$"], b"Rust\nrust\nRusty\nA Rust\nRest", 0);
    compare(&["-G", "^.$"], b"\n\r\nx\nxy", 0);
    compare(&["--basic-regexp", "^$"], b"x\n\nx", 0);
    compare(&["-c", "-e", "a^b", "-e", "a$b"], b"ab\na^b\na$b\n", 0);
    compare(&["-G", "^^a"], b"a\n^a\n", 0);
    compare(&["-G", "a$$"], b"a\na$\n", 0);
    compare(&["-G", "a+?"], b"a\naa\na+?\n", 0);
    compare(&["-F", "^.$"], b"x\n^.$\n", 0);
    compare(&["-G", "-F", "x"], b"", 2);
}

#[test]
fn basic_regex_dot_uses_bytes_or_utf8_characters_according_to_locale() {
    let args = ["^.$"];
    let input = "锈\nx\n".as_bytes();
    for (locale, expected) in [("C", "x\n"), ("C.utf8", "锈\nx\n")] {
        for program in [env!("CARGO_BIN_EXE_rgrep"), "/usr/bin/grep"] {
            let output = run_in_locale(program, &args, input, locale);
            assert!(output.status.success());
            assert_eq!(output.stdout, expected.as_bytes());
            assert!(output.stderr.is_empty());
        }
    }
}

#[test]
fn basic_regex_character_lists_and_ranges() {
    let sample = b"a\nb\nz\n-\n[\n]\n&\n0\n9\n";
    for pattern in [
        "^[a-z]$",
        "^[^a-z]$",
        "[]]",
        "[a-]",
        "[--a]",
        "[[-]",
        "[a&&b]",
        "[[:digit:]a-z]",
        "[[.a.]]",
        "[[=a=]]",
    ] {
        compare(&[pattern], sample, 0);
    }
    for pattern in ["[", "[]", "[z-a]", "[a-b-c]", "[[:bogus:]]", "[:digit:]"] {
        compare(&[pattern], b"", 2);
    }
}

#[test]
fn basic_regex_named_classes_are_locale_aware() {
    compare(&["^[[:alpha:]_]$"], b"a\n_\n0\n ", 0);
    compare(&["[[:space:]]"], b"a\n \n\t\n0", 0);
    let args = ["^[[:digit:]]$"];
    let input = "1\n١\n".as_bytes();
    let actual = run_in_locale(env!("CARGO_BIN_EXE_rgrep"), &args, input, "C.utf8");
    let expected = run_in_locale("/usr/bin/grep", &args, input, "C.utf8");
    assert_eq!(actual.status, expected.status);
    assert_eq!(actual.stdout, expected.stdout);
    assert_eq!(actual.stderr, expected.stderr);
}

#[test]
fn basic_regex_repeats_the_preceding_atom() {
    let data = b"\na\nb\naa\naaa\nab\n*\n**\n{2}\n";
    for pattern in [
        "^a*$",
        "^[ab]*$",
        "^**$",
        "**",
        "^.*$",
        r"^a\+$",
        r"^a\?$",
        r"^a\{2\}$",
        r"^a\{1,2\}$",
        r"^a\{,2\}$",
        r"^a\{2,\}$",
        r"^a\{,\}$",
        r"^a*\+$",
        r"^\{2\}$",
    ] {
        compare(&[pattern], data, 0);
    }
    for pattern in [
        r"a\{",
        r"a\{1}",
        r"a\{b\}",
        r"a\{2,1\}",
        r"a\{32768\}",
        "\\",
    ] {
        compare(&[pattern], b"", 2);
    }
}

#[test]
fn basic_regex_escapes_ordinary_punctuation() {
    let data = b".\n*\n\\\n[\n$\n^\na{2}\n";
    for pattern in [
        r"^\.$", r"^\*$", r"^\\$", r"^\[$", r"^\$$", r"^\^$", r"a{2}",
    ] {
        compare(&[pattern], data, 0);
    }
}

#[test]
fn basic_regex_groups_are_single_repeatable_atoms() {
    let input = b"\na\nb\nab\nabab\naba\nabb\nbc\nbbbc\nc\n";
    for pattern in [
        r"^\(ab\)*$",
        r"^\(ab\)\{2\}$",
        r"^\(a\|\(b\|c\)\)\+$",
        r"^\(ab\|bc\)\?$",
        r"^\(a\|b\)*\+$",
    ] {
        compare(&[pattern], input, 0);
    }
    compare(&["-vn", r"^\(a\|ab\)$"], b"a\nab\n\nb\nac\n", 0);
}

#[test]
fn basic_regex_branches_have_their_own_anchors() {
    let input = b"a\nb\nab\nxa\nbxx\nxxb\nc\n^b\na$\na$b\n(a|b)\n";
    compare(&[r"^a$\|^b$"], input, 0);
    compare(&[r"\(a$\|^b\)"], input, 0);
    compare(&[r"^\(^a\|b$\)$"], input, 0);
    compare(&[r"^\(a$b\)$"], input, 0);
    compare(&[r"^\(a\|b\)$"], b"ab\nba\n", 1);
    compare(&[r"^(a|b)$"], input, 0);
    compare(&["-F", r"\(a\|b\)"], b"b\n\\(a\\|b\\)\n", 0);
}

#[test]
fn basic_regex_accepts_empty_branches_and_reports_unbalanced_groups() {
    let input = b"\nx\na\n";
    for pattern in [r"^\(\)$", r"^a\|$", r"\|", r"^\(a\|\)$"] {
        compare(&[pattern], input, 0);
    }
    for pattern in [r"\(", r"\)", r"\(\(a\)", r"\(a\)\)"] {
        compare(&[pattern], b"", 2);
    }
}

#[test]
fn basic_regex_back_references_use_captured_text() {
    let input = b"\na\naa\nab\nabab\nabba\naaa\naa0\n";
    for pattern in [
        r"^\(ab\)\1$",
        r"^\(a\)\?\1$",
        r"^\(\(a\)\(b\)\)\3\2$",
        r"^\(a\)\10$",
        r"^\(\)\1$",
        r"^\(a\|ab\)\1$",
        r"^\(\(a\)\|\(b\)\)\2$",
    ] {
        compare(&[pattern], input, 0);
    }
    compare(&["-n", "-e", r"^\(ab\)\1$", "-e", "^aa$"], input, 0);
    compare(&[r"^\(ab\)\1$"], b"ab\nabba\n", 1);
    for pattern in [r"\1", r"\1\(a\)", r"\(a\1\)", r"\(a\)\2"] {
        compare(&[pattern], b"", 2);
    }
}

#[test]
fn basic_regex_back_references_can_repeat_utf8_text() {
    let args = [r"^\(.\)\1$"];
    let input = "你你\n你好\naa\n".as_bytes();
    for program in [env!("CARGO_BIN_EXE_rgrep"), "/usr/bin/grep"] {
        let output = run_in_locale(program, &args, input, "C.utf8");
        assert!(output.status.success());
        assert_eq!(output.stdout, "你你\naa\n".as_bytes());
        assert!(output.stderr.is_empty());
    }
}

#[test]
fn basic_regex_gnu_extensions_cover_words_and_whitespace() {
    let input = b"word\nword!\nsword\nword_1\nx word y\nx\ty\nx y\n1\n_\n-!\na\x0bb\n";
    for pattern in [
        r"\<word\>",
        r"\bword\b",
        r"\Bword",
        r"^\w\+$",
        r"^\W\+$",
        r"\s",
        r"\S",
        r"\Aword",
        r"\<\(word\)\>\s\1",
    ] {
        // \A is not a GNU escape; it finds the literal A in this locale.
        let status = if matches!(pattern, r"\Aword" | r"\<\(word\)\>\s\1") {
            1
        } else {
            0
        };
        compare(&[pattern], input, status);
    }
    compare(&[r"\`word\'"], input, 0);
    compare(
        &[r"\<\(word\)\>\s\1"],
        b"word word\nsword word\nword swords\n",
        0,
    );
}

#[test]
fn extended_regex_has_unescaped_operators() {
    let input = b"\na\naa\nab\nabab\nabc\nabd\n(a|b)\na)\na{2\n";
    for pattern in [
        r"^(ab){2}$",
        r"^ab(c|d)?$",
        r"^a+$",
        r"^a{,2}$",
        r"^\(a\|b\)$",
        r"a)",
        r"a{2",
        r"^(a)\1$",
        r"a$$",
    ] {
        compare(&["-E", pattern], input, 0);
    }
    compare(&["--extended-regexp", r"^(a|b)$"], input, 0);
    compare(&["-En", r"^(ab)+$"], input, 0);
    compare(&["-E", "a^"], input, 1);
    compare(&["-E", "(a"], input, 2);
    compare(&["-E", r"\1(a)"], input, 2);
    compare(&["-E", "-G", "a"], input, 2);
    compare(&["-E", "-F", "a"], input, 2);
}

#[test]
fn line_regexp_limits_each_pattern_to_a_whole_record() {
    let input = b"a\nab\nabc\nbad\nb\n\n";
    compare(&["-xn", r"a\|b"], input, 0);
    compare(&["-Ex", "a|b"], input, 0);
    compare(&["-Fx", "a\nb"], input, 0);
    compare(&["--line-regexp", ""], input, 0);
    compare(&["-vx", "a"], input, 0);
    compare(&["-x", r"\(a\)\1"], b"aaa\naa\nabaa\n", 0);
    compare(&["-x", "b"], b"ab\nbc\n", 1);
}

#[test]
fn word_regexp_checks_both_neighbors_of_the_match() {
    let input = b"cat\ncats\nscat\ncat-dog\ncat_dog\n@\na@b\nx @ y\n\n";
    compare(&["-w", "cat"], input, 0);
    compare(&["-Fw", "@"], input, 0);
    compare(&["--word-regexp", ""], input, 0);
    compare(&["-xw", "cat"], input, 0);
    compare(&["-Ew", "cat|dog"], input, 0);
    compare(&["-w", "@@"], input, 1);
    compare(&["-w", r"\(ab\)\1"], b"x abab y\nxabab\n", 0);
}

#[test]
fn case_flags_follow_the_last_choice() {
    let input = b"Rust\nrust\nRUST\nRusty\nrust-lang\n";
    compare(&["-in", "^rust$"], input, 0);
    compare(&["-Fiw", "rust"], input, 0);
    compare(&["-ix", "rust"], input, 0);
    compare(&["-i", "--no-ignore-case", "rust"], input, 0);
    compare(&["--no-ignore-case", "--ignore-case", "rust"], input, 0);
    compare(&["-y", "rust"], input, 0);
    compare(&["-i", r"^\(a\)\1$"], b"aA\nAa\nab\n", 0);
    let input = "Ä\nä\nA\n".as_bytes();
    for program in [env!("CARGO_BIN_EXE_rgrep"), "/usr/bin/grep"] {
        let output = run_in_locale(program, &["-Fi", "ä"], input, "C.utf8");
        assert!(output.status.success());
        assert_eq!(output.stdout, "Ä\nä\n".as_bytes());
        assert!(output.stderr.is_empty());
    }
}

#[test]
fn only_matching_prints_nonempty_leftmost_longest_pieces() {
    let input = b"an ana\nx\nbanana\nx ana";
    compare(&["-on", "ana"], input, 0);
    compare(&["-oE", "a|ana"], input, 0);
    compare(&["-oE", "^|ana"], input, 0);
    compare(&["-oF", "a\nana"], input, 0);
    compare(&["-oF", "a\nana\n"], input, 0);
    compare(&["-ow", "ana"], input, 0);
    compare(&["-oc", "ana"], input, 0);
    compare(&["-ov", "ana"], input, 0);
    compare(&["-o", "^"], input, 0);
    compare(&["-o", r"\(ab\)\1"], b"xababxababa\n", 0);
    compare(&["--only-matching", "-w", "-F", "@"], b"x @ @ y\na@b\n", 0);
    compare(&["-o", "-n", "x", "-", "-"], b"xx\n", 0);
}

#[test]
fn only_matching_handles_utf8_byte_ranges() {
    let input = "你 rust 锈\n燕燕\n".as_bytes();
    for program in [env!("CARGO_BIN_EXE_rgrep"), "/usr/bin/grep"] {
        let output = run_in_locale(program, &["-oE", "^|你|燕燕"], input, "C.utf8");
        assert!(output.status.success());
        assert_eq!(output.stdout, "你\n燕燕\n".as_bytes());
        assert!(output.stderr.is_empty());
    }
}

#[test]
fn byte_offsets_count_input_bytes_not_characters() {
    let data = "错 x x\nno\n好 x".as_bytes();
    compare(&["-bn", "x"], data, 0);
    compare(&["-bon", "x"], data, 0);
    compare(&["--byte-offset", "-v", "x"], data, 0);
    compare(&["-bc", "x"], data, 0);
    compare(&["-b", "Rust", "tests/gnu_data/lines.txt", "-"], data, 0);
    compare(&["-bo", "x"], b"\r\nxx\r\nx", 0);
}

#[test]
fn initial_tab_aligns_record_prefixes_without_changing_counts() {
    let path = "tests/gnu_data/lines.txt";
    compare(&["-Tbn", "Rust", path], b"", 0);
    compare(&["-Tonb", "Rust", path], b"", 0);
    compare(&["-Tn", "x"], b"abcx\nx", 0);
    compare(&["--initial-tab", "-H", "x"], b"x", 0);
    compare(&["-T", "x"], b"x", 0);
    compare(&["-THc", "Rust", path], b"", 0);
}

#[test]
fn null_filename_only_replaces_the_filename_separator() {
    let path = "tests/gnu_data/lines.txt";
    compare(&["-ZHn", "Rust", path], b"", 0);
    compare(&["-Zl", "Rust", path], b"", 0);
    compare(&["-ZL", "missing", path], b"", 1);
    compare(&["-ZHc", "Rust", path], b"", 0);
    compare(&["--null", "-THn", "Rust", path], b"", 0);
    compare(&["-Z", "Rust", path], b"", 0);
}

#[test]
fn after_context_groups_adjacent_records() {
    let input = b"x\nx\none\ntwo\nskip\nx\nlast\n";
    compare(&["-nA2", "x"], input, 0);
    compare(&["--after-context=0", "x"], input, 0);
    compare(&["-bnA1", "-m1", "x"], input, 0);
    compare(&["-cA1", "x"], input, 0);
    compare(
        &["-HA1", "Rust", "tests/gnu_data/lines.txt", "-"],
        b"Rust\nlast\n",
        0,
    );
    compare(&["-A", "-1", "x"], input, 2);
    compare(&["-A", "bad", "x"], input, 2);
}

#[test]
fn before_context_keeps_only_the_needed_input_records() {
    let input = b"0\n1\nx\n3\n4\nx\n6\n7\n8\n9\nx\n";
    compare(&["-bnB2", "x"], input, 0);
    compare(&["--before-context=9", "-m1", "x"], input, 0);
    compare(&["-nB2", "-A1", "x"], input, 0);
    compare(&["-nB0", "x"], input, 0);
    compare(&["-B1", "x"], b"no\n", 1);
}

#[test]
fn symmetric_context_is_a_default_for_both_sides() {
    let input = b"0\n1\n2\nx\n4\n5\n6\n7\n8\nx\n10\n11\n12\n";
    compare(&["-C2", "-n", "x"], input, 0);
    compare(&["-A1", "--context=3", "-n", "x"], input, 0);
    compare(&["-3", "-B1", "-n", "x"], input, 0);
    compare(&["-C1", "-C2", "-n", "x"], input, 0);
}

#[test]
fn context_group_separator_can_be_changed_or_removed() {
    let input = b"x\na\nb\nc\nx\n";
    compare(&["-A0", "--group-separator=next", "x"], input, 0);
    compare(&["-B0", "--group-separator=", "x"], input, 0);
    compare(
        &["-C0", "--group-separator=next", "--no-group-separator", "x"],
        input,
        0,
    );
    compare(
        &[
            "-C0",
            "--no-group-separator",
            "--group-separator",
            "next",
            "x",
        ],
        input,
        0,
    );
    compare(&["--group-separator=next", "x"], input, 0);
}

#[test]
fn only_matching_hides_context_without_losing_group_boundaries() {
    let input = b"x\nsome context\nx\none\ntwo\nthree\nx\n";
    compare(&["-o", "-A2", "-n", "x"], input, 0);
    compare(&["-o", "-C0", "-n", "x"], input, 0);
}

#[test]
fn null_data_changes_record_boundaries_but_not_count_or_file_lists() {
    let input = b"x\nhi\n\0Y\0X\0Q\0x";
    compare(&["-zn", "^x.*"], input, 0);
    compare(&["--null-data", "^x.hi.$"], input, 0);
    compare(&["-z", "^x$"], input, 0);
    compare(&["-zob", "^x.*"], input, 0);
    compare(&["-zA0", "-n", "x"], input, 0);
    compare(&["-zHc", "x"], input, 0);
    compare(&["-zZHl", "x"], input, 0);
}

#[test]
fn binary_policy_changes_nul_handling_and_reporting() {
    let input = b"hit\nother\0hit\nhit\0hit\n";
    compare(&["hit"], input, 0);
    compare(&["-s", "hit"], input, 0);
    compare(&["-o", "hit"], input, 0);
    compare(&["-c", "^hit$"], input, 0);
    compare(&["-q", "hit"], input, 0);
    compare(&["-l", "hit"], input, 0);
    compare(&["-I", "hit"], input, 1);
    compare(&["-Ic", "hit"], input, 1);
    compare(&["--binary-files=without-match", "-a", "hit"], input, 0);
    compare(&["-a", "--binary-files=binary", "hit"], input, 0);
    compare(&["--binary-files", "text", "-U", "hit"], input, 0);
}

#[test]
fn invalid_utf8_output_respects_binary_policy() {
    let data = b"x\n\xffx\n";
    for args in [["-s", "x"], ["-I", "x"], ["-a", "x"], ["-c", "x"]] {
        let expected = run_in_locale("/usr/bin/grep", &args, data, "C.utf8");
        let actual = run_in_locale(env!("CARGO_BIN_EXE_rgrep"), &args, data, "C.utf8");
        assert_eq!(actual.status, expected.status, "{args:?}");
        assert_eq!(actual.stdout, expected.stdout, "{args:?}");
        assert_eq!(actual.stderr, expected.stderr, "{args:?}");
    }
}

#[test]
fn recursive_walk_keeps_path_prefixes_and_directory_mode() {
    let dir = "tests/gnu_data/recursive";
    compare(&["-rn", "x", dir], b"", 0);
    compare(&["--recursive", "-h", "x", dir], b"", 0);
    compare(&["-d", "recurse", "x", dir], b"", 0);
    compare(&["-dskip", "x", dir], b"", 1);
    compare(&["-r", "-dread", "x", dir], b"", 2);
    compare(&["-r", "x", "tests/gnu_data/no-such-file", dir], b"", 2);
}

#[test]
fn recursive_links_are_followed_only_when_requested() {
    use std::fs;
    use std::os::unix::fs::symlink;
    struct Fixture(std::path::PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let path = std::env::temp_dir().join(format!("rgrep-links-{}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let fixture = Fixture(path);
    fs::write(fixture.0.join("file"), b"x\n").unwrap();
    symlink("file", fixture.0.join("link")).unwrap();
    symlink(".", fixture.0.join("loop")).unwrap();
    let dir = fixture.0.to_str().unwrap();
    let link = fixture.0.join("link");
    compare(&["-r", "x", link.to_str().unwrap()], b"", 0);
    compare(&["-r", "x", dir], b"", 0);
    compare(&["-R", "x", dir], b"", 0);
}

#[test]
fn device_mode_distinguishes_empty_from_skipped() {
    compare(&["-L", "x", "/dev/null"], b"", 1);
    compare(&["-L", "-Dskip", "x", "/dev/null"], b"", 1);
    compare(&["-L", "--devices=read", "x", "/dev/null"], b"", 1);
    compare(&["-D", "invalid", "x"], b"", 2);
}

#[test]
fn file_rules_decide_by_last_match_and_first_rule_default() {
    let dir = "tests/gnu_data/recursive";
    compare(&["-r", "--include=*.txt", "x", dir], b"", 0);
    compare(&["-r", "--include=*.txt", "--exclude=*", "x", dir], b"", 1);
    compare(
        &["-r", "--exclude=*", "--include=[fn]*.txt", "x", dir],
        b"",
        0,
    );
    compare(
        &[
            "-r",
            "--exclude-from=tests/gnu_data/exclude-globs.txt",
            "x",
            dir,
        ],
        b"",
        0,
    );
    compare(&["-r", "--exclude-dir=sub/", "x", dir], b"", 0);
    compare(&["-r", "--exclude-dir=recursive", "x", dir], b"", 1);
    compare(&["-r", "--include=recursive/*.txt", "x", dir], b"", 1);
    compare(
        &[
            "--exclude",
            "recursive/*.log",
            "x",
            "tests/gnu_data/recursive/skip.log",
        ],
        b"",
        1,
    );
    compare(
        &["--exclude-from=tests/gnu_data/no-such-file", "x", dir],
        b"",
        2,
    );
}

#[test]
fn perl_regex_keeps_lookaround_and_capture_behavior() {
    let input = b"foo\nfoobar\nbarfoo\nabab\nab\ncat\nCAT\n";
    compare(&["-P", "foo(?=bar)"], input, 0);
    compare(&["--perl-regexp", r"(?<=foo)bar"], input, 0);
    compare(&["-Po", r"foo\Kbar"], input, 0);
    compare(&["-P", r"^(ab)\1$"], input, 0);
    compare(&["-Piw", "cat"], input, 0);
    compare(&["-P", "-e", "foo", "-e", "foo"], input, 0);
    compare(&["-P", "-e", "foo", "-e", "bar"], input, 2);
    compare(&["-P", "foo\nbar"], input, 2);
    compare(&["-P", "-f", "/dev/null"], input, 1);
    compare(&["-Pz", "^x.y$"], b"x\ny\0x\0", 1);
    compare(&["-Pz", "(?s)^x.y$"], b"x\ny\0x\0", 0);
    for pattern in ["(", "[", "*a"] {
        compare(&["-P", pattern], b"", 2);
    }
    compare(&["-P", "-m0", "("], b"", 1);
    compare(&["-P", "-E", "a"], input, 2);
}

#[test]
fn perl_regex_preserves_default_ascii_shorthand_in_utf8_locale() {
    let input = "1\n١\né\n_\n".as_bytes();
    for pattern in [r"\d", r"\w", r"[[:digit:]]", r"\p{L}"] {
        let args = ["-P", pattern];
        let expected = run_in_locale("/usr/bin/grep", &args, input, "C.utf8");
        let actual = run_in_locale(env!("CARGO_BIN_EXE_rgrep"), &args, input, "C.utf8");
        assert_eq!(actual.status, expected.status, "{pattern}");
        assert_eq!(actual.stdout, expected.stdout, "{pattern}");
        assert_eq!(actual.stderr, expected.stderr, "{pattern}");
    }
}

#[test]
fn line_buffered_flushes_before_the_input_pipe_closes() {
    use std::io::{BufRead, BufReader};
    use std::sync::mpsc;
    use std::time::Duration;
    for program in [env!("CARGO_BIN_EXE_rgrep"), "/usr/bin/grep"] {
        for (flag, delimiter) in [("-a", b'\n'), ("-z", 0)] {
            let mut child = Command::new(program)
                .args(["--line-buffered", flag, "x"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let (send, receive) = mpsc::channel();
            let stdout = child.stdout.take().unwrap();
            let handle = std::thread::spawn(move || {
                let mut result = Vec::new();
                BufReader::new(stdout)
                    .read_until(delimiter, &mut result)
                    .unwrap();
                let _ = send.send(result);
            });
            let mut stdin = child.stdin.take().unwrap();
            stdin.write_all(&[b'x', delimiter]).unwrap();
            let got = receive.recv_timeout(Duration::from_secs(2));
            drop(stdin);
            let status = child.wait().unwrap();
            handle.join().unwrap();
            assert_eq!(got.unwrap(), &[b'x', delimiter], "{program} {flag}");
            assert!(status.success());
        }
    }
}

#[test]
fn color_markers_cover_matches_prefixes_and_context() {
    let input = b"a\nax xb\nskip\nx\nlast\n";
    compare(&["--color=always", "x"], input, 0);
    compare(&["--colour=always", "-Hbn", "x"], input, 0);
    compare(&["--color=always", "-Hc", "x"], input, 0);
    compare(&["--color=always", "-Zl", "x"], input, 0);
    compare(&["--color=always", "-ZHn", "x"], input, 0);
    compare(&["--color=always", "-oE", "x|xx"], b"xx\n", 0);
    compare(&["--color=auto", "x"], input, 0);
    compare(&["--color=always", "--color=never", "x"], input, 0);
    let args = ["--color=always", "-v", "-n", "-A1", "x"];
    let theme = [
        ("GREP_COLORS", "rv:ms=31:mc=32:sl=34:cx=35:ln=36:se=33:ne"),
        ("GREP_COLOR", "33"),
    ];
    let expected = run_with_env("/usr/bin/grep", &args, input, "C", &theme);
    let actual = run_with_env(env!("CARGO_BIN_EXE_rgrep"), &args, input, "C", &theme);
    assert_eq!(actual.status, expected.status);
    assert_eq!(actual.stdout, expected.stdout);
    assert_eq!(actual.stderr, expected.stderr);
}

#[test]
fn option_parsing_recognizes_abbreviations_and_reports_gnu_diagnostics() {
    let input = b"x\nother\nx\n";
    compare(&["--line-n", "x"], input, 0);
    compare(&["--col=always", "x"], input, 0);
    compare(&["-n2", "x"], input, 0);
    compare(&["-2n", "x"], input, 0);
    compare(&["-u", "--unix-byte-offsets", "x"], input, 0);
    compare(&["-d", "s", "x"], input, 0);
    compare(&["-d", "r", "x"], input, 1);
    compare(&["-d", "bogus", "x"], input, 1);
    compare(&["--binary-files=b", "x"], input, 2);
    for args in [
        &[][..],
        &["-q"][..],
        &["-J"][..],
        &["--co", "x"][..],
        &["--lin", "x"][..],
        &["--bad=X", "x"][..],
        &["--line-number=1", "x"][..],
        &["--help", "-J"][..],
        &["--binary-files"][..],
    ] {
        compare(args, b"", 2);
    }
}

#[test]
fn help_version_and_posix_order_are_explicit() {
    let program = env!("CARGO_BIN_EXE_rgrep");
    let help = run(program, &["--help"], b"");
    assert!(help.status.success());
    let help_text = String::from_utf8(help.stdout).unwrap();
    assert!(help_text.contains("--null-data"));
    assert!(help_text.contains("--perl-regexp"));
    assert_eq!(
        run(program, &["--color=bad"], b"").stdout,
        help_text.as_bytes()
    );
    let version = run(program, &["--help", "-V"], b"");
    assert!(version.status.success());
    assert!(
        String::from_utf8(version.stdout)
            .unwrap()
            .starts_with("rgrep ")
    );
    let args = ["x", "-n"];
    let env = [("POSIXLY_CORRECT", "1")];
    let expected = run_with_env("/usr/bin/grep", &args, b"x\n", "C", &env);
    let actual = run_with_env(program, &args, b"x\n", "C", &env);
    assert_eq!(actual.status, expected.status);
    assert_eq!(actual.stdout, expected.stdout);
    assert_eq!(actual.stderr, expected.stderr);
}

#[test]
fn compatibility_regressions_have_exact_output_and_diagnostics() {
    let input = b"\na\nabc\nxxa\naba\nb\nskip\nx\n";
    for options in [
        &["-H", "-T", "-Z", "-n", "-B1", "a"][..],
        &["-H", "-T", "-Z", "a*"][..],
        &["-o", "-v", "-A1", "a"][..],
        &["-E", "*a"][..],
        &["-Eo", "a|+b"][..],
        &["-Eo", "{2}"][..],
        &["-E", "(^*a)"][..],
        &["--fixed-regexp", "a"][..],
    ] {
        compare(options, input, 0);
    }
    compare(&[r"a\{2\,3\}"], input, 2);
    for name in ["--no-", "--l", "--f", "--d", "--b", "--i"] {
        compare(&[name, "x"], b"", 2);
    }
}

#[test]
fn utf8_classes_and_word_boundaries_follow_debian_locale() {
    let input = "a\né\n你\n😀\n١\n1\nⅧ\n⅛\n\u{301}\néé\né a\nİ\n\u{a0}\n\u{2002}\n　\n—\n\t\néx\nx\u{301}\n".as_bytes();
    for pattern in [
        "[[:alpha:]]",
        "[[:alnum:]]",
        "[[:digit:]]",
        "[[:upper:]]",
        "[[:lower:]]",
        "[[:space:]]",
        "[[:graph:]]",
        "[[:print:]]",
        "[[:punct:]]",
        "[[:blank:]]",
        "[[:cntrl:]]",
        r"\w",
        r"\s",
        r"\<x\>",
        r"\bx\b",
    ] {
        for flag in ["-n", "-o", "-w"] {
            let args = [flag, pattern];
            let expected = run_in_locale("/usr/bin/grep", &args, input, "C.utf8");
            let actual = run_in_locale(env!("CARGO_BIN_EXE_rgrep"), &args, input, "C.utf8");
            assert_eq!(actual.status, expected.status, "{args:?}");
            assert_eq!(actual.stdout, expected.stdout, "{args:?}");
            assert_eq!(actual.stderr, expected.stderr, "{args:?}");
        }
    }
}

#[test]
fn locale_case_families_preserve_the_original_output_bytes() {
    let data = "k\nK\nK\ni\nI\nİ\nı\nß\nẞ\ns\nS\nſ\nΣ\nσ\nς\nμ\nµ\nΜ\nǳ\nǱ\nǲ\n".as_bytes();
    for pattern in [
        "k", "K", "i", "İ", "s", "ß", "Σ", "µ", "ǲ", "^[a-z]$", "[^a-z]",
    ] {
        for args in [["-in", pattern], ["-iob", pattern], ["-Fix", pattern]] {
            let expected = run_in_locale("/usr/bin/grep", &args, data, "C.utf8");
            let actual = run_in_locale(env!("CARGO_BIN_EXE_rgrep"), &args, data, "C.utf8");
            assert_eq!(actual.status, expected.status, "{args:?}");
            assert_eq!(actual.stdout, expected.stdout, "{args:?}");
            assert_eq!(actual.stderr, expected.stderr, "{args:?}");
        }
    }
}

#[test]
fn selector_and_fragment_extractor_preserve_ere_edge_cases() {
    let input = b"a\nb\nabc\nab\nxxa\n)a\nab )a\na)b\nab)\nx\n";
    compare(&["-Eo", "(^*a)"], input, 0);
    compare(&["-Ewo", "(^*a)"], input, 0);
    compare(&["-Eo", "a^*b"], input, 0);
    compare(&["-Ew", "a)b"], input, 0);
    compare(&["-Ex", "a)b"], input, 0);
    compare(&["-Ewo", "a)b"], input, 0);
    compare(&["-Ew", "a)b"], b"a)b\n", 1);
    compare(&["-Ex", r"(a)\1"], b"aa\nab\n", 0);
    compare(&["--e", "a"], b"", 2);
}

#[test]
fn early_closed_output_pipe_terminates_with_sigpipe() {
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;
    use std::os::unix::process::ExitStatusExt;
    for program in [env!("CARGO_BIN_EXE_rgrep"), "/usr/bin/grep"] {
        // Close before spawning, so another parallel test cannot transiently
        // inherit a still-open reader between fork and exec.
        let (reader, writer) = UnixStream::pair().unwrap();
        drop(reader);
        let writer: OwnedFd = writer.into();
        let mut child = Command::new(program)
            .args(["--line-buffered", "x"])
            .stdin(Stdio::piped())
            .stdout(Stdio::from(writer))
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(b"x\n").unwrap();
        let result = child.wait_with_output().unwrap();
        assert_eq!(result.status.signal(), Some(13), "{program}: {result:?}");
        assert!(result.stderr.is_empty());
    }
}

#[test]
fn only_matching_keeps_adjacent_nonword_bytes_and_utf8_characters() {
    let input = "é\né-é\nx\u{301}-\n \u{301}\n".as_bytes();
    for locale in ["C", "C.utf8"] {
        for pattern in [".", "[^a-z]", "(.)"] {
            let args = ["-Ewo", pattern];
            let expected = run_in_locale("/usr/bin/grep", &args, input, locale);
            let actual = run_in_locale(env!("CARGO_BIN_EXE_rgrep"), &args, input, locale);
            assert_eq!(actual.status, expected.status, "{args:?} {locale}");
            assert_eq!(actual.stdout, expected.stdout, "{args:?} {locale}");
            assert_eq!(actual.stderr, expected.stderr, "{args:?} {locale}");
        }
    }
}

#[test]
fn bre_and_ere_backreference_spans_use_posix_longest_match() {
    let input = b"abab\nababab\nabaa\nababa\naa\n";
    compare(&["-Eobn", r"(ab|a)\1|ababab"], input, 0);
    compare(&["-obn", r"\(ab\|a\)\1\|ababab"], input, 0);
    compare(&["-Eo", r"^(ab)\1|a"], b"abab\nababab\nxabab\n", 0);
    compare(&["-Po", r"(ab|a)\1|ababab"], input, 0);
}

#[test]
fn nullable_word_patterns_can_select_multibyte_nonword_gaps_without_output_fragments() {
    let data = "x\u{301}y\nx😀y\nx—y\nxéy\nxあy\nx\u{a0}y\nx-y\nx--y\n".as_bytes();
    for (mode, pattern) in [
        ("-G", ""),
        ("-F", ""),
        ("-P", ""),
        ("-E", "a*"),
        ("-E", r"(a?)\1"),
        ("-G", r"\B"),
        ("-G", r"\(\B\|a*\)"),
    ] {
        for flags in ["-wn", "-wno", "-iwn", "-iwno"] {
            let args = [mode, flags, "-e", pattern];
            let expected = run_in_locale("/usr/bin/grep", &args, data, "C.utf8");
            let actual = run_in_locale(env!("CARGO_BIN_EXE_rgrep"), &args, data, "C.utf8");
            assert_eq!(actual.status, expected.status, "{args:?}");
            assert_eq!(actual.stdout, expected.stdout, "{args:?}");
            assert_eq!(actual.stderr, expected.stderr, "{args:?}");
        }
    }
}
