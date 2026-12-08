#!/usr/bin/env python3
"""Deterministic GNU grep 3.11 comparison on Debian (standard library only)."""

import argparse
import errno
import itertools
import os
import random
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def batch(label, locale, patterns, option_sets, data):
    for pattern, options in itertools.product(patterns, option_sets):
        yield label, locale, [*options, pattern], data, False


def cases():
    ascii_data = (
        b"\na\nb\nabc\nab\naaa\naab\n{2}\n--\n#a\nax\na a\n123\n"
        b"-\n*\naA\n(a|b)\nabab\na)b\nfoo bar\nfoo123\nx\tx\ny\n"
    )
    utf8_data = (
        "a\né\n你\n😀\n١\n1\nⅧ\n⅛\n\u0301\néé\né a\nİ\nİi\nK\n"
        "ſ\n\u00a0\n\u2002\n　\n—\n\t\n"
    ).encode()
    yield from batch("base", "C",
        ["a", "", "^a", "a$", "^a*$", r"a\|b", r"\(ab\)\+", r"\(ab\)\1",
         r"\ba", r"^a\{,2\}$", "[[:digit:]]", "[a-z]", r"^.\?$"],
        [[], ["-n"], ["-c"], ["-v"], ["-on"], ["-b"], ["-w"], ["-x"],
         ["-n", "-A1", "-B1"], ["-m1", "-A2"], ["-i"], ["-no", "--color=always"]], ascii_data)
    yield from batch("ere", "C",
        ["a|ab", "a{1,2}", "a{2,1}", "a{32768}", "a{2", "a{b}", "a{1,2x}",
         "a{,}", "a**", "^(a|ab)*$", "a++", "*a", "a|+b", "(^*a)", "{2}", "a)b",
         "(a", "[[]", "[]", "[", r"\<a\>", r"(a|ab)\1", r"(a|ab)\1|ab"],
        [["-E"], ["-Eo"], ["-Ewo"]], ascii_data)
    yield from batch("bre", "C",
        ["*a", r"^\{2\}", r"^a^\|b$", r"^\(a^\|b$\)$", r"^a$\+$",
         r"\(a\|ab\)\1", r"\(a\|ab\)\1\|ab", r"\(a\)\2", r"\(a\)^\1",
         r"\(^a\|b$\)", r"a\{2", r"a\{2\,3\}", r"\1", "\\", r"\a"],
        [[], ["-o"]], ascii_data)
    yield from batch("binary", "C", ["a", "^a$", "x", "^.$", ""],
        [[], ["-a"], ["-I"], ["-c"], ["-n"], ["-z"], ["-ozb"], ["-z", "-v"],
         ["-zH", "-A1"], ["-s"], ["-v"], ["-o"], ["--binary-files=text", "-z", "-E"]],
        b"a\0a\n\0b\nx\xff\ny\0")
    yield from batch("locale", "C.utf8",
        ["^.$", "[[:alpha:]]", "[[:alnum:]]", "[[:digit:]]", "[[:upper:]]",
         "[[:lower:]]", "[[:space:]]", "[[:graph:]]", "[[:print:]]", "[[:punct:]]",
         "[[:blank:]]", "[[:cntrl:]]", r"\w", r"\s", "^[a-z]$", "é", "k", "i", "s"],
        [[], ["-i"], ["-o"], ["-w"]], utf8_data)
    yield from batch("perl", "C.utf8",
        ["foo", "(?<=f)oo", r"f\Koo", r"\d", r"\w", "(?i)é", r"(?<=\w)é",
         "[[:digit:]]", "^.$", r"\p{L}", r"\1", "(", "(?=a)a", "a{2,1}", "a|ab"],
        [["-P"], ["-Po"], ["-Pw"], ["-Pz"]], utf8_data + b"foo\nab\nabaa\n")
    yield from batch("prefix", "C", ["a", "a*", "a|ab", r"\(a\|ab\)"],
        [["-H", "-T", "-Z"], ["-H", "-T", "-Z", "-n"],
         ["-H", "-T", "-Z", "-n", "-B1"], ["-o", "-v", "-A1"],
         ["-oc", "-A1"], ["-v", "--color=always", "-A1"],
         ["-o", "--color=always", "-A1"], ["-Tbn", "-o", "-E"]], ascii_data)
    for argv in [
        ["--no-", "x"], ["--b", "x"], ["--f", "x"], ["--e", "x"], ["--i", "x"],
        ["--d", "x"], ["--l", "x"], ["--v", "x"], ["--u", "x"], ["--bin", "x"],
        ["--quiet=2"], ["-n", "-e"], ["-m", "abc", "x"], ["-m", "18446744073709551615", "x"],
    ]:
        yield "cli", "C", argv, ascii_data, False
    randomizer = random.Random(1417)
    patterns = ["", "a", "é", "a|ab", "a*", "ab|", "(a|ab)*", "(.)", r"(a|ab)\1",
                "^a$", "a{1,2}", r"(a?)\1", r"(ab|a)\1|ababab", r"\b(a|b)\b",
                "[[:upper:]]", "[^a-z]"]
    options = [[], ["-o"], ["-x"], ["-w"], ["-obn"], ["-i", "-w"],
               ["-m1", "-A2", "-bn"], ["-m2", "-B1", "-v"], ["-o", "-v", "-C1"],
               ["--color=always", "-A2", "-v"], ["-I", "-A1"], ["-a", "-o"],
               ["-x", "-o"], ["-w", "-o"]]
    for pattern, opts, locale in itertools.product(patterns, options, ["C", "C.utf8"]):
        lines = ["".join(randomizer.choices("abAx-é\u0301 ", k=randomizer.randrange(8)))
                 for _ in range(11)]
        lines += ["abab", "ababab", "a", "ab", "ababa", "aa", ""]
        yield "generated", locale, ["-E", *opts, pattern], "\n".join(lines).encode(), False
    for argv in [
        ["-bn", "x"], ["-m1", "-A2", "-bn", "x"], ["-m1", "-A2", "-bn", "x", "-", "-"],
        ["-m1", "-n", "x"], ["-m0", "x"], ["-l", "x"], ["-q", "x"],
    ]:
        yield "seek", "C", argv, b"!\nalpha\nx\nskip\nx\nlast\n", True


def outcome(program, argv, data, locale, seek):
    kwargs = dict(executable=program, env={"LC_ALL": locale, "TERM": "xterm"},
                  capture_output=True, cwd=ROOT, timeout=5)
    if not seek:
        result = subprocess.run(["rgrep", *argv], input=data, **kwargs)
        return result.returncode, result.stdout, result.stderr
    with tempfile.TemporaryFile() as stream:
        stream.write(data)
        stream.seek(2)
        result = subprocess.run(["rgrep", *argv], stdin=stream, **kwargs)
        return result.returncode, result.stdout, result.stderr, stream.tell()


def terminal_outcome(program, argument, term):
    master, slave = os.openpty()
    env = {"LC_ALL": "C"}
    if term is not None:
        env["TERM"] = term
    try:
        try:
            with subprocess.Popen(["rgrep", argument, "-n", "x"], executable=program,
                                  stdin=subprocess.PIPE, stdout=slave, stderr=subprocess.PIPE,
                                  env=env, cwd=ROOT) as child:
                _, stderr = child.communicate(b"x\n", timeout=5)
                status = child.returncode
        finally:
            os.close(slave)
        chunks = []
        while True:
            try:
                chunk = os.read(master, 4096)
            except OSError as error:
                if error.errno != errno.EIO:
                    raise
                break
            if not chunk:
                break
            chunks.append(chunk)
        return status, b"".join(chunks), stderr
    finally:
        os.close(master)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rgrep", type=Path, default=ROOT / "target/debug/rgrep")
    parser.add_argument("--grep", type=Path, default=Path("/usr/bin/grep"))
    args = parser.parse_args()
    reference, candidate = str(args.grep.resolve()), str(args.rgrep.resolve())
    checked = exact = identity = 0
    failures = []
    for label, locale, argv, data, seek in cases():
        checked += 1
        want = outcome(reference, argv, data, locale, seek)
        got = outcome(candidate, argv, data, locale, seek)
        if argv == ["--v", "x"]:
            # Version output must identify each program instead of impersonating GNU grep.
            if want[0] == got[0] == 0 and b"(GNU grep)" in want[1] and b"(PCRE2 " in got[1] and not (want[2] or got[2]):
                identity += 1
                continue
        if want == got:
            exact += 1
        else:
            failures.append((label, locale, argv, want, got))
    for argument, terminal in itertools.product(["--color=auto", "--color=always", "--color=never"], ["xterm", "dumb", None]):
        checked += 1
        want = terminal_outcome(reference, argument, terminal)
        got = terminal_outcome(candidate, argument, terminal)
        if want == got:
            exact += 1
        else:
            failures.append(("tty", terminal, [argument], want, got))
    for label, locale, argv, want, got in failures:
        print(f"{label} {locale} {argv!r}\n  GNU:   {want!r}\n  rgrep: {got!r}")
    print(f"{checked} cases: {exact} exact, {identity} program identity, {len(failures)} unexpected differences")
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
