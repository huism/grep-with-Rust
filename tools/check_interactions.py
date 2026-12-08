#!/usr/bin/env python3
"""Additional GNU grep 3.11 comparisons for filesystem and record interactions."""
import itertools
import os
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
GNU = "/usr/bin/grep"
OUR = ROOT / "target/debug/rgrep"


def cases():
    for flags, pattern, data in itertools.product(
        ([], ["-c"], ["-w"], ["-x"], ["-v"], ["-vL"], ["-vo"], ["-q"], ["-Zlc"],
         ["-m1"], ["-bHn"], ["-B2", "-A1"], ["-ozb"], ["-a"], ["-I"], ["-z"],
         ["-v", "-C1", "--group-separator=@@"], ["-Tn", "-A1", "--color=always"]),
        ("", "hit", "x|hit", "^$", "[[:alpha:]]+"),
        (b"hit\nx\nhit hit", b"\x00x\n\x00hit\x00", b"\nhit\n\xffhit\n", "é 😀\nx\u0301y\nhit".encode()),
    ):
        yield ["-E", *flags, pattern], data
    for flags, paths, pattern in itertools.product(
        ([], ["-c"], ["-q"], ["-s"], ["-L"], ["-l"], ["-vm0"], ["-v"], ["-C1", "-H"]),
        (["a", "b"], ["absent", "a"], ["a", "absent"], ["d", "b"], ["-", "b", "-"]),
        ("hit", "", "absent"),
    ):
        yield [*flags, pattern, *paths], b"x\nhit\nhit"
    for flags in (["-A0"], ["-B0"], ["-o"], ["-v"], ["-m1"], ["-x"], ["-w"], ["-i"], ["-b"]):
        for patterns in (["-f", "empty"], ["-e", "", "-e", ""], ["-f", "pats", "-e", "hit"]):
            yield [*flags, *patterns, "a", "absent"], b""
    for flag in ("-dskip", "-Dskip", "--include=*.txt", "--exclude=b", "--exclude-dir=d", "-R", "-r"):
        yield ["-r", flag, "hit", "d"], b""
    for val in ("-2", "+1", "2x", "0", "-0", "1", "999999999999999999999999"):
        yield ["-m", val, "hit", "absent", "a"], b""
    for word in ("--", "--col=always", "--coun", "--lin", "--fil", "--re", "--ve", "--with", "--unknown"):
        if word == "--ve":  # Project identification is tested separately.
            continue
        yield [word, "hit", "a"], b""


def main():
    checked = differences = 0
    with tempfile.TemporaryDirectory() as folder:
        d = Path(folder)
        for path, data in [("a", b"hit\nmiss\nhit\n"), ("b", b"x\n"), ("empty", b""), ("pats", b"x\n")]:
            (d / path).write_bytes(data)
        (d / "d/sub").mkdir(parents=True)
        (d / "d/sub/file.txt").write_bytes(b"hit\n")
        (d / "d/b").write_bytes(b"hit\n")
        (d / "d/link").symlink_to("sub")
        for loc in ("C", "C.utf8"):
            for args, data in cases():
                def invoke(exe):
                    p = subprocess.run(["rgrep", *args], executable=exe, cwd=d,
                        env={"LC_ALL": loc, "TERM": "dumb"}, input=data, capture_output=True, timeout=4)
                    return p.returncode, p.stdout, p.stderr
                expected, actual = invoke(GNU), invoke(OUR)
                checked += 1
                if actual != expected:
                    differences += 1
                    print(loc, repr(args), repr(data), "\n  GNU", repr(expected), "\n  ours", repr(actual))
    print(f"{checked} cases, {differences} differences")
    return bool(differences)


if __name__ == "__main__":
    raise SystemExit(main())
