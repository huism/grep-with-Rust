#!/usr/bin/env python3
"""Compare GNU's published declarative regex examples without running archive code."""
import argparse
import hashlib
import io
from pathlib import Path
import subprocess
import tarfile

ROOT = Path(__file__).resolve().parents[1]
ARCHIVE_SHA256 = "1db2aedde89d0dea42b16d9528f894c8d15dae4e190b59aecc78f5a951276eab"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    args = parser.parse_args()
    raw = args.archive.read_bytes()
    if hashlib.sha256(raw).hexdigest() != ARCHIVE_SHA256:
        parser.error("expected the GNU grep 3.11 tar.xz archive")
    cases = failures = 0
    with tarfile.open(fileobj=io.BytesIO(raw), mode="r:xz") as archive:
        for name, syntax in [("bre", "-G"), ("ere", "-E"), ("spencer1", "-E")]:
            table = archive.extractfile(f"grep-3.11/tests/{name}.tests").read()
            for index, row in enumerate(table.splitlines(), 1):
                if row.startswith(b"#") or row.count(b"@") != 2:
                    continue
                status, pattern, text = row.split(b"@")
                if status not in [b"0", b"1", b"2"]:
                    continue
                for loc in ("C", "C.utf8", "en_US.utf8"):
                    def invoke(exe):
                        p = subprocess.run(["rgrep", syntax, "-e", pattern], executable=exe,
                            env={"LC_ALL": loc}, input=text + b"\n", capture_output=True, timeout=5)
                        return p.returncode, p.stdout, p.stderr
                    want = invoke("/usr/bin/grep")
                    got = invoke(ROOT / "target/debug/rgrep")
                    cases += 1
                    if got != want:
                        failures += 1
                        print(name, index, loc, pattern, text, want, got)
    print(f"{cases} upstream table comparisons, {failures} differences")
    return bool(failures)


if __name__ == "__main__":
    raise SystemExit(main())
