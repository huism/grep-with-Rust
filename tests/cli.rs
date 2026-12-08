#[cfg(test)]
mod rgrep_cli_tests {
    use std::{
        io::Write,
        os::unix::process::CommandExt,
        process::{Command, Output, Stdio},
    };

    fn run(program: &str, args: &[&str], input: &[u8]) -> Output {
        let mut child = Command::new(program)
            .arg0("rgrep")
            .env("LC_ALL", "C")
            .env_remove("POSIXLY_CORRECT")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                if let Err(e) = stdin.write_all(input) {
                    assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe);
                }
            });
            child.wait_with_output().unwrap()
        })
    }

    #[track_caller]
    fn compare(args: &[&str], input: &[u8], status: i32) {
        let expected = run("/usr/bin/grep", args, input);
        let actual = run(env!("CARGO_BIN_EXE_rgrep"), args, input);
        assert_eq!(expected.status.code(), Some(status), "{args:?}");
        assert_eq!(actual.status.code(), Some(status), "{args:?}");
        assert_eq!(actual.stdout, expected.stdout, "stdout for {args:?}");
        assert_eq!(actual.stderr, expected.stderr, "stderr for {args:?}");
    }

    // 额外给 /usr/bin/grep 传递额外参数
    #[track_caller]
    #[allow(dead_code)]
    fn compare_extra(args: &[&str], extr_args: &[&str], input: &[u8], status: i32) {
        let final_rags: &[&str] = &[args, extr_args].concat();
        let expected = run("/usr/bin/grep", final_rags, input);
        let actual = run(env!("CARGO_BIN_EXE_rgrep"), args, input);
        assert_eq!(expected.status.code(), Some(status), "{args:?}");
        assert_eq!(actual.status.code(), Some(status), "{args:?}");
        assert_eq!(actual.stdout, expected.stdout, "stdout for {args:?}");
        assert_eq!(actual.stderr, expected.stderr, "stderr for {args:?}");
    }

    #[test]
    fn plain_text_from_stdin_or_file() {
        compare(&["Rust"], b"Rust\nrust\nLearn Rust", 0);
        compare(&["Rust", "-"], b"Rust\r\nx\n", 0);
        compare(&["Rust", "tests/data/lines.txt"], b"", 0);
        compare(&["missing"], b"Rust", 1);
    }

    #[test]
    fn plain_text_from_stdin_or_files() {
        compare(&["Rust"], b"Rust\nrust\nLearn Rust", 0);
        compare(&["Rust", "-"], b"Rust\r\nx\n", 0);
        compare(
            &["Rust", "tests/data/lines.txt", "tests/data/lines2.txt"],
            b"",
            0,
        );
    }

    #[test]
    fn plain_text_from_missing_file() {
        let result = run(
            env!("CARGO_BIN_EXE_rgrep"),
            &["Rust", "tests/data/no-such-file.txt"],
            b"",
        );
        assert_eq!(result.status.code(), Some(2));
        assert!(result.stdout.is_empty());
        assert!(String::from_utf8_lossy(&result.stderr).contains("No such file or directory"));
    }

    #[test]
    fn plain_text_from_bre_is_reported() {
        let result = run(env!("CARGO_BIN_EXE_rgrep"), &["R.ust"], b"Rust\n");
        assert_eq!(result.status.code(), Some(2));
        assert!(result.stdout.is_empty());
        assert!(
            String::from_utf8_lossy(&result.stderr)
                .contains("basic regular expressions are pending")
        );
    }

    #[test]
    fn invalid_param() {
        let result = run(
            env!("CARGO_BIN_EXE_rgrep"),
            &["-noparam", "Rust", "tests/data/no-such-file.txt"],
            b"",
        );
        assert_eq!(result.status.code(), Some(2));
        assert!(result.stdout.is_empty());
        assert!(String::from_utf8_lossy(&result.stderr).contains("unsupported option"));
    }

    #[test]
    fn fixed_strings_and_multi_patterns() {
        compare(&["--fixed-strings", "[ok]"], b"Rust\n[ok]\nLearn Rust", 0);
        compare(&["-F", "[ok]"], b"Rust\n[ok]\nLearn Rust", 0);
        compare(&["-F", "one\ntwo"], b"two\none\nthree\n", 0);
        compare(&["--", "-x"], b"left-x\nx", 0);
        compare(&["锈"], "Rust\n锈\n铁锈\n".as_bytes(), 0);
    }

    #[test]
    fn empty_inputs_and_patterns() {
        compare(&[""], b"", 1);
        compare(&[""], b"\n\nlast", 0);
        compare(&["-F", "one\n"], b"two\n", 0);
    }

    #[test]
    fn line_number_in_one_file() {
        compare(&["-n", "Rust", "tests/data/lines.txt"], b"", 0);
        compare(&["Rust", "-n", "tests/data/lines.txt"], b"", 0);
        compare(&["Rust", "tests/data/lines.txt", "-n"], b"", 0);
        compare(&["--line-number", "Rust", "tests/data/lines.txt"], b"", 0);
        compare(&["Rust", "--line-number", "tests/data/lines.txt"], b"", 0);
        compare(&["Rust", "tests/data/lines.txt", "--line-number"], b"", 0);
    }

    #[test]
    fn line_number_in_files() {
        compare(
            &[
                "-n",
                "Rust",
                "tests/data/lines.txt",
                "tests/data/lines2.txt",
            ],
            b"",
            0,
        );
        compare(
            &[
                "--line-number",
                "Rust",
                "tests/data/lines.txt",
                "tests/data/lines2.txt",
            ],
            b"",
            0,
        );
    }

    #[test]
    fn line_number_with_input_lines() {
        compare(&["-n", "yes"], b"no\nyes\n\nno\nyes", 0);
        compare(&["--line-number", ""], b"\n\nlast", 0);
        compare(&["-n", "missing", "-"], b"x\n", 1);
    }

    #[test]
    fn line_number_with_fixed_strings() {
        compare(&["-nF", "."], b"abc\n.\n", 0);
        compare(&["-Fn", "[ok]"], b"abc\n.\n[ok]\nlast", 0);
        compare(
            &["--line-number", "--fixed-strings", "a\nb"],
            b"b\nc\na\n",
            0,
        );
    }

    #[test]
    fn inverted_match() {
        compare(&["-v", "match"], b"match\nskip\n", 0);
        compare(&["-vv", "match"], b"match\nskip\nlast", 0);
        compare(&["--invert-match", "match"], b"match\nskip\n", 0);
        compare(&["-v", "nomatch"], b"", 1);
        compare(&["-v", ""], b"match\n\nskip\n", 1);
    }

    #[test]
    fn inverted_match_with_other_args() {
        compare(&["-vn", "match"], b"match\nskip\n", 0);
        compare(&["-vvn", "match"], b"match\nskip\nlast", 0);
        compare(&["-vnF", "[ok]"], b"[ok]\nskip\nlast", 0);
    }

    #[test]
    fn count_selected_lines() {
        compare(&["-c", "Rust", "tests/data/lines.txt"], b"", 0);
        compare(&["--count", "Rust", "tests/data/lines.txt"], b"", 0);
        compare(&["-c", "x"], b"", 1);
        compare(&["-cn", "x"], b"", 1);
        compare(&["-cv", "x"], b"", 1);
        compare(&["-cnv", "x"], b"", 1);
        compare(&["-cn", "x"], b"x\ny\nz", 0);
        compare(&["-cv", "x"], b"x\ny\nz", 0);
        compare(&["-cnv", "x"], b"x\ny\nz", 0);
    }

    #[test]
    fn show_filename() {
        compare(&["-H", "Rust", "tests/data/lines.txt"], b"", 0);
        compare(&["--with-filename", "Rust", "tests/data/lines.txt"], b"", 0);
        compare(
            &[
                "-h",
                "Rust",
                "tests/data/lines.txt",
                "tests/data/lines2.txt",
            ],
            b"",
            0,
        );
        compare(
            &[
                "--no-filename",
                "Rust",
                "tests/data/lines.txt",
                "tests/data/lines2.txt",
            ],
            b"",
            0,
        );
        compare(&["-nh", "Rust", "tests/data/lines.txt"], b"", 0);
        compare(&["-nvh", "Rust", "tests/data/lines.txt"], b"", 0);
        compare(
            &[
                "-nvH",
                "Rust",
                "tests/data/lines.txt",
                "tests/data/lines2.txt",
            ],
            b"",
            0,
        );
        compare(&["-HH", "x"], b"x\ny\nz\n", 0);
        compare(&["-H", "x"], b"\ny\nz\n", 1);
        compare(&["-cH", "x"], b"\ny\nz\n", 1);
        compare(&["--with-filename", "-c", "x"], b"\ny\nz\n", 1);
        compare(&["-H", "x", "-hh"], b"x\ny\nz\n", 0);
    }

    #[test]
    fn label() {
        compare(&["--label=God", "-nH", "x"], b"x\ny\nz\n", 0);
        compare(&["--label=God", "-vH", "x"], b"x\ny\nz\n", 0);
        compare(&["--label=God", "-Hc", "x"], b"x\ny\nz\n", 0);
        compare(&["--label=God", "-Hn", "x"], b"y\nz\n", 1);
        compare(&["--label=God", "-Hnv", "x"], b"x\ny\nz\n", 0);
        compare(&["--label=God", "-H", "--label=Gog", "x"], b"x\ny\nz\n", 0);
        compare(&["--label", "God", "-H", "x"], b"x\ny\nz\n", 0);
        compare(
            &["--label=stdin", "-n", "Rust", "-", "tests/data/lines.txt"],
            b"Rust\n",
            0,
        );
        compare(&["--label", "", "-Hc", "x"], b"x\n", 0);
    }

    #[test]
    fn files_with_matches() {
        compare(&["-l", "Rust"], b"x\nRust\ny\nz", 0);
        compare(&["--files-with-matches", "Rust"], b"x\nRust\ny\nz", 0);
        compare(&["-l", "Rust", "-n"], b"x\nRust\ny\nz", 0);
        compare(&["-l", "Rust", "-H"], b"x\nRust\ny\nz", 0);
        compare(&["-l", "Rust", "-c"], b"x\nRust\ny\nz", 0);
        compare(&["-l", "Rust", "-v"], b"x\nRust\ny\nz", 0);
        compare(&["-l", "Rust", "-vncH"], b"x\nRust\ny\nz", 0);
        compare(&["-l", "missing"], b"x\nRust\ny\nz", 1);
        compare(&["-l", "missing", "-vncH"], b"x\nRust\ny\nz", 0);

        compare(&["-L", "missing"], b"x\nRust\ny\nz", 1);
        compare(&["--files-without-match", "missing"], b"x\nRust\ny\nz", 1);
        compare(&["-L", "missing", "-vncH"], b"x\nRust\ny\nz", 0);
        compare(&["-L", "Rust"], b"x\nRust\ny\nz", 0);
        compare(&["-L", "Rust", "-vncH"], b"x\nRust\ny\nz", 0);

        compare(&["-l", "match", "tests/data/lines.txt"], b"", 0);
        compare(&["-L", "match", "tests/data/lines.txt"], b"", 0);
        compare(
            &[
                "-l",
                "match",
                "tests/data/lines.txt",
                "tests/data/lines2.txt",
            ],
            b"",
            0,
        );
        compare(
            &[
                "-l",
                "match",
                "tests/data/lines.txt",
                "tests/data/lines2.txt",
                "-nvcH",
            ],
            b"",
            0,
        );
    }
}
