//! GNU grep 3.11 compatibility cases from docs/REVIEW-F01-F06.md.
#![cfg(target_os = "linux")]

use std::{
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::unix::{ffi::OsStrExt, process::ExitStatusExt},
    path::PathBuf,
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    thread,
    time::{Duration, Instant},
};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = loop {
            let path = std::env::temp_dir().join(format!(
                "rgrep-review-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => break path,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{e}"),
            }
        };
        let f = Self(dir);
        fs::write(f.0.join("a"), b"hit\n").unwrap();
        fs::write(f.0.join("b"), b"miss\n").unwrap();
        f
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_rgrep"));
        cmd.current_dir(&self.0)
            .env("LC_ALL", "C")
            .env_remove("POSIXLY_CORRECT")
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd
    }

    fn append_to_a(&self) -> File {
        OpenOptions::new()
            .append(true)
            .open(self.0.join("a"))
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[track_caller]
fn expect(out: Output, status: i32, stdout: &[u8], stderr: &[u8]) {
    assert_eq!(out.status.code(), Some(status), "{out:?}");
    assert_eq!(out.stdout, stdout);
    assert_eq!(out.stderr, stderr);
}

fn feed(mut cmd: Command, data: &[u8]) -> Output {
    let mut child = cmd.stdin(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    thread::scope(|scope| {
        scope.spawn(move || {
            if let Err(e) = stdin.write_all(data) {
                assert_eq!(e.kind(), io::ErrorKind::BrokenPipe);
            }
        });
        child.wait_with_output().unwrap()
    })
}

#[test]
fn append_checks_file_identity_and_preserves_later_inputs() {
    let f = Fixture::new();
    fs::hard_link(f.0.join("a"), f.0.join("alias")).unwrap();
    for (args, status, after, diag) in [
        (
            "hit a",
            2,
            "hit\n",
            "rgrep: a: input file is also the output\n",
        ),
        (
            "none alias",
            2,
            "hit\n",
            "rgrep: alias: input file is also the output\n",
        ),
        ("-c hit a", 0, "hit\n1\n", ""),
        ("-l hit a", 0, "hit\na\n", ""),
        ("-L none a", 1, "hit\na\n", ""),
        (
            "hit a -",
            2,
            "hit\n(standard input):hit\n",
            "rgrep: a: input file is also the output\n",
        ),
    ] {
        fs::write(f.0.join("a"), b"hit\n").unwrap();
        let mut cmd = f.cmd(&args.split_whitespace().collect::<Vec<_>>());
        cmd.stdout(f.append_to_a());
        expect(feed(cmd, b"hit\n"), status, b"", diag.as_bytes());
        assert_eq!(fs::read(f.0.join("a")).unwrap(), after.as_bytes());
    }
    fs::write(f.0.join("a"), b"hit\n").unwrap();
    let out = f
        .cmd(&["hit", "-"])
        .stdin(File::open(f.0.join("a")).unwrap())
        .stdout(f.append_to_a())
        .output()
        .unwrap();
    expect(
        out,
        2,
        b"",
        b"rgrep: (standard input): input file is also the output\n",
    );
    assert_eq!(fs::read(f.0.join("a")).unwrap(), b"hit\n");
}

#[test]
fn only_a_literal_dash_means_stdin() {
    let f = Fixture::new();
    fs::write(f.0.join("-"), b"file hit\n").unwrap();
    for (name, code, out, err) in [
        ("-", 0, "(standard input):stdin hit\n", ""),
        ("./-", 0, "./-:file hit\n", ""),
        ("-/", 2, "", "rgrep: -/: Not a directory\n"),
        ("-/.", 2, "", "rgrep: -/.: Not a directory\n"),
    ] {
        expect(
            feed(f.cmd(&["-H", "--", "hit", name]), b"stdin hit\n"),
            code,
            out.as_bytes(),
            err.as_bytes(),
        );
    }
}

#[test]
fn inverted_empty_pattern_depends_on_list_mode() {
    let f = Fixture::new();
    for opts in ["-v", "-vc", "-vl", "-Fvc"] {
        expect(f.cmd(&[opts, "", "absent"]).output().unwrap(), 1, b"", b"");
    }
    expect(f.cmd(&["-vc", "", "a"]).output().unwrap(), 1, b"", b"");
    expect(
        f.cmd(&["-vL", "", "a", "b"]).output().unwrap(),
        1,
        b"a\nb\n",
        b"",
    );
    expect(
        f.cmd(&["-vL", "", "absent"]).output().unwrap(),
        2,
        b"",
        b"rgrep: absent: No such file or directory\n",
    );
    expect(
        f.cmd(&["-Fvc", "x\n", "a"]).output().unwrap(),
        1,
        b"0\n",
        b"",
    );
}

#[test]
fn last_list_option_wins_and_suppresses_count() {
    let f = Fixture::new();
    for (args, expected) in [
        (&["-lL", "hit", "a", "b"][..], b"b\n"),
        (&["-Ll", "hit", "a", "b"], b"a\n"),
        (&["-lLc", "hit", "a", "b"], b"b\n"),
        (
            &[
                "--files-without-match",
                "--files-with-matches",
                "-c",
                "hit",
                "a",
                "b",
            ],
            b"a\n",
        ),
    ] {
        expect(f.cmd(args).output().unwrap(), 0, expected, b"");
    }
}

#[test]
fn filenames_and_labels_preserve_bytes() {
    let f = Fixture::new();
    let name = OsStr::from_bytes(b"p\xff");
    fs::write(f.0.join(name), b"hit\n").unwrap();
    for (opt, pat, status, out) in [
        ("-H", "hit", 0, &b"p\xff:hit\n"[..]),
        ("-Hc", "hit", 0, b"p\xff:1\n"),
        ("-l", "hit", 0, b"p\xff\n"),
        ("-L", "none", 1, b"p\xff\n"),
    ] {
        expect(
            f.cmd(&[opt, pat]).arg(name).output().unwrap(),
            status,
            out,
            b"",
        );
        let mut cmd = f.cmd(&["--label"]);
        cmd.arg(name).args([opt, pat]);
        expect(feed(cmd, b"hit\n"), status, out, b"");
    }
}

#[test]
fn list_modes_complete_before_pipe_eof_when_a_line_is_selected() {
    let f = Fixture::new();
    for flag in ["-l", "-L"] {
        let mut child = f.cmd(&[flag, "hit"]).stdin(Stdio::piped()).spawn().unwrap();
        let mut writer = child.stdin.take().unwrap();
        writer.write_all(b"miss\nhit\n").unwrap();
        let end = Instant::now() + Duration::from_secs(3);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() >= end {
                let _ = child.kill();
                let _ = child.wait();
                panic!("{flag} waited for EOF after a match");
            }
            thread::sleep(Duration::from_millis(10));
        }
        expect(
            child.wait_with_output().unwrap(),
            0,
            if flag == "-l" {
                b"(standard input)\n"
            } else {
                b""
            },
            b"",
        );
        drop(writer);
        expect(
            feed(f.cmd(&[flag, "hit"]), b"miss\n"),
            1,
            if flag == "-L" {
                b"(standard input)\n"
            } else {
                b""
            },
            b"",
        );
    }
}

#[test]
fn repeated_stdin_uses_the_remaining_stream() {
    let f = Fixture::new();
    let mut long = b"hit\n".to_vec();
    long.extend(b"x\n".repeat(524288));
    long.extend(b"hit\n");
    for (data, l, big_l) in [
        (
            &b"hit\nx\n\nhit"[..],
            "(standard input)\n",
            "(standard input)\n",
        ),
        (&long[..], "(standard input)\n(standard input)\n", ""),
    ] {
        fs::write(f.0.join("stream"), data).unwrap();
        for (flag, expected) in [("-l", l), ("-L", big_l)] {
            let args = [flag, "hit", "-", "-"];
            expect(feed(f.cmd(&args), data), 0, expected.as_bytes(), b"");
            let out = f
                .cmd(&args)
                .stdin(File::open(f.0.join("stream")).unwrap())
                .output()
                .unwrap();
            expect(out, 0, expected.as_bytes(), b"");
        }
    }
}

#[test]
fn read_errors_finalize_counts_and_lists_but_open_errors_do_not() {
    let f = Fixture::new();
    fs::create_dir(f.0.join("d")).unwrap();
    for (flag, name, out) in [
        ("-c", "d", "d:0\na:1\n"),
        ("-L", "d", "d\n"),
        ("-l", "d", "a\n"),
        ("-c", "absent", "a:1\n"),
        ("-L", "absent", ""),
    ] {
        let diag = if name == "d" {
            "rgrep: d: Is a directory\n"
        } else {
            "rgrep: absent: No such file or directory\n"
        };
        expect(
            f.cmd(&[flag, "hit", name, "a"]).output().unwrap(),
            2,
            out.as_bytes(),
            diag.as_bytes(),
        );
    }
}

#[test]
fn output_and_diagnostic_failures_keep_the_expected_status() {
    let f = Fixture::new();
    let full = || OpenOptions::new().write(true).open("/dev/full").unwrap();
    expect(
        f.cmd(&["hit", "a"]).stdout(full()).output().unwrap(),
        2,
        b"",
        b"rgrep: write error: No space left on device\n",
    );
    expect(
        f.cmd(&["hit", "absent"]).stderr(full()).output().unwrap(),
        2,
        b"",
        b"",
    );
    expect(
        f.cmd(&["--invalid"]).stderr(full()).output().unwrap(),
        2,
        b"",
        b"",
    );
}

#[test]
fn closed_output_pipe_terminates_by_signal() {
    let f = Fixture::new();
    let (reader, writer) = io::pipe().unwrap();
    drop(reader);
    let out = f.cmd(&["hit", "a"]).stdout(writer).output().unwrap();
    assert_eq!(out.status.signal(), Some(13));
    assert_eq!(out.status.code(), None);
    assert!(out.stderr.is_empty());
}

#[test]
fn read_diagnostic_precedes_buffered_count_when_streams_are_merged() {
    let f = Fixture::new();
    fs::create_dir(f.0.join("d")).unwrap();
    let path = f.0.join("merged");
    let output = File::create(&path).unwrap();
    let status = f
        .cmd(&["-c", "hit", "d"])
        .stderr(output.try_clone().unwrap())
        .stdout(output)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(2));
    assert_eq!(fs::read(path).unwrap(), b"rgrep: d: Is a directory\n0\n");
}

#[test]
fn quiet_exits_on_first_selected_line_even_after_input_errors() {
    let f = Fixture::new();
    for flag in ["-q", "--quiet", "--silent", "-lqc", "-qL"] {
        expect(
            f.cmd(&[flag, "hit", "a", "absent"]).output().unwrap(),
            0,
            b"",
            b"",
        );
        expect(
            f.cmd(&[flag, "hit", "absent", "a"]).output().unwrap(),
            0,
            b"",
            b"rgrep: absent: No such file or directory\n",
        );
        expect(f.cmd(&[flag, "hit", "b"]).output().unwrap(), 1, b"", b"");
    }
    expect(
        feed(f.cmd(&["--", "--silent"]), b"--silent\n"),
        0,
        b"--silent\n",
        b"",
    );
}

#[test]
fn suppress_input_diagnostics_without_hiding_search_outcomes() {
    let f = Fixture::new();
    expect(
        f.cmd(&["-sq", "hit", "absent", "a"]).output().unwrap(),
        0,
        b"",
        b"",
    );
    expect(
        f.cmd(&["-qs", "hit", "absent", "b"]).output().unwrap(),
        2,
        b"",
        b"",
    );
    expect(
        f.cmd(&["--no-messages", "hit", "absent", "a"])
            .output()
            .unwrap(),
        2,
        b"a:hit\n",
        b"",
    );
}

#[test]
fn max_count_one_allows_bounded_append_and_recursive_dash_is_a_file() {
    let f = Fixture::new();
    let out = f
        .cmd(&["-m1", "hit", "a"])
        .stdout(f.append_to_a())
        .output()
        .unwrap();
    expect(out, 0, b"", b"");
    assert_eq!(fs::read(f.0.join("a")).unwrap(), b"hit\nhit\n");
    fs::write(f.0.join("-"), b"file only\n").unwrap();
    expect(
        feed(f.cmd(&["-r", "only"]), b"stdin only\n"),
        0,
        b"-:file only\n",
        b"",
    );
}

#[test]
fn zero_limit_file_listing_still_checks_operands() {
    let f = Fixture::new();
    expect(
        f.cmd(&["-Lm0", "hit", "a", "absent"]).output().unwrap(),
        2,
        b"a\n",
        b"rgrep: absent: No such file or directory\n",
    );
    expect(
        f.cmd(&["-Lqm0", "hit", "absent"]).output().unwrap(),
        1,
        b"",
        b"",
    );
}

#[test]
fn implicit_recursion_keeps_dot_relative_names() {
    let f = Fixture::new();
    expect(
        f.cmd(&["-r", "--exclude-dir=.", "hit"]).output().unwrap(),
        0,
        b"a:hit\n",
        b"",
    );
}

#[test]
fn ere_leading_anchor_repetition_warns_and_selects() {
    let f = Fixture::new();
    expect(
        feed(f.cmd(&["-E", "$*"]), b"x\n"),
        0,
        b"x\n",
        b"rgrep: warning: * at start of expression\n",
    );
}

#[test]
fn perl_dollar_does_not_match_before_a_newline_inside_a_nul_record() {
    let f = Fixture::new();
    expect(feed(f.cmd(&["-zP", "x$"]), b"x\n\0"), 1, b"", b"");
    expect(feed(f.cmd(&["-zP", "x$"]), b"x\0"), 0, b"x\0", b"");
}
