#!/usr/bin/env python3
"""Run selected functional CLI scripts from the pinned GNU grep release in a disposable tree."""
import argparse
import hashlib
import io
import os
import re
import sys
from pathlib import Path
import subprocess
import tarfile
import tempfile

from check_upstream_tables import ARCHIVE_SHA256, ROOT

NAMES = """status two-files options empty empty-line match-lines count-newline file grep-dir
initial-tab max-count-vs-context include-exclude skip-read binary-file-matches encoding-error
color-colors pcre-ascii-digits pcre-context pcre-count pcre-o pcre-w pcre-wx-backref pcre-z
word-multi-file word-delim-multibyte z-anchor-newline equiv-classes backref-word
backslash-dot case-fold-char-class case-fold-char-type
context-0 r-dot posix-bracket fgrep-longest case-fold-backref pcre pcre-utf8 pcre-utf8-w
write-error-msg multiple-begin-or-end-line char-class-multibyte
high-bit-range multibyte-white-space utf8-bracket case-fold-char-range case-fold-titlecase
word-multibyte unibyte-binary unibyte-bracket-expr unibyte-negated-circumflex
symlink skip-device empty-line-mb backref-alt""".split()


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("archive", type=Path)
    ap.add_argument("--program", type=Path, default=ROOT / "target/debug/rgrep")
    ap.add_argument("--compare-debian", action="store_true",
                    help="compare full script outcomes with the installed /usr/bin/grep")
    args = ap.parse_args()
    if args.compare_debian:
        def results(program):
            child = subprocess.run([sys.executable, __file__, str(args.archive), "--program", str(program)],
                                   capture_output=True, check=False)
            if child.returncode not in (0, 1) or child.stderr or b"upstream CLI scripts:" not in child.stdout:
                raise RuntimeError((program, child.returncode, child.stdout, child.stderr))
            # diff adds a timestamp after a tab on filename headers.
            return child.returncode, re.sub(rb"(?m)^((?:---|\+\+\+) [^\t\n]+)\t[^\n]+", rb"\1", child.stdout)
        baseline = results("/usr/bin/grep")
        candidate = results(args.program)
        print(candidate[1].decode(errors="replace"), end="")
        if baseline != candidate:
            print("Different Debian baseline:", baseline)
            return True
        print("Candidate and Debian outcomes agree, including any reported upstream failure.")
        return False
    raw = args.archive.read_bytes()
    if hashlib.sha256(raw).hexdigest() != ARCHIVE_SHA256:
        ap.error("incorrect GNU grep 3.11 archive")
    passed = skipped = failed = 0
    with tempfile.TemporaryDirectory() as tmp, tarfile.open(fileobj=io.BytesIO(raw)) as tar:
        base = Path(tmp)
        tests = base / "tests"
        tests.mkdir()
        (base / "src").mkdir()
        (base / "src/grep").symlink_to(args.program.resolve())
        for name in ["init.cfg", "init.sh", *NAMES]:
            (tests / name).write_bytes(tar.extractfile("grep-3.11/tests/" + name).read())
        # The upstream harness probes MB_CUR_MAX. Use the installed compiler
        # and libc to query the actual named locale; never fake locale support.
        subprocess.run(["cc", "-x", "c", "-", "-o", str(tests/"get-mb-cur-max")],
            input=b'#include <locale.h>\n#include <stdio.h>\n#include <stdlib.h>\n'
                  b'int main(int n,char**v){if(n!=2||!setlocale(LC_CTYPE,v[1]))return 1;'
                  b'printf("%zu\\n",(size_t)MB_CUR_MAX);return 0;}', check=True)
        for name in NAMES:
            env = dict(os.environ, srcdir=str(tests), abs_srcdir=str(tests),
                       abs_top_builddir=str(base), abs_top_srcdir=str(base), top_srcdir=str(base),
                       LC_ALL="C", LOCALE_FR="none", LOCALE_FR_UTF8="none", AWK="awk", PCRE_WORKS="1",
                       built_programs="grep", GREP_TEST_NAME=name, PACKAGE_VERSION="3.11",
                       PATH=str(base/"src")+":"+os.environ["PATH"])
            p = subprocess.run(["sh", "-c", 'exec 9>&2; . "$0"', str(tests/name)],
                               cwd=tests, env=env, capture_output=True, timeout=30)
            if p.returncode == 0:
                passed += 1
            elif p.returncode == 77:
                skipped += 1
                print("SKIP", name, p.stderr.decode(errors="replace"))
            else:
                failed += 1
                print("FAIL", name, p.returncode, (p.stdout+p.stderr).decode(errors="replace"))
    print(f"{len(NAMES)} upstream CLI scripts: {passed} passed, {skipped} skipped, {failed} failed")
    return bool(failed)


if __name__ == "__main__":
    raise SystemExit(main())
