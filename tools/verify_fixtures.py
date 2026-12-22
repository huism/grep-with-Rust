#!/usr/bin/env python3
"""在参照 grep 上复核 tests/data/fixtures.json 的 18 个固定用例。

用法（从仓库根目录）：
    python3 tools/verify_fixtures.py [--bin 待测二进制] [参照grep路径]

--bin 时对待测二进制（而非参照程序）复核同一组夹具；两者都不依赖
系统 grep 的交互，仅参照模式需要 GNU grep。

参照程序默认依次探测 $GREP_RS_REF_GREP、/usr/bin/grep、/bin/grep，
并要求 --version 输出含 "GNU grep"，否则报错退出（PATH 上的 grep
可能是 ugrep 等非 GNU 实现，不得用作基线）。

环境固定为 LC_ALL=C、TERM=dumb，清除 GREP_OPTIONS，管道输入输出，
独立临时目录中运行（保证名为 absent 的文件不存在）。
每行输出 PASS/FAIL 及期望与实际差异摘要；全部通过退出 0，否则退出 1。
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile

FIXTURES = os.path.join(os.path.dirname(__file__), os.pardir,
                        "tests", "data", "fixtures.json")


def find_reference():
    candidates = []
    env = os.environ.get("GREP_RS_REF_GREP")
    if env:
        candidates.append(env)
    candidates += ["/usr/bin/grep", "/bin/grep"]
    for path in candidates:
        if not path or not os.path.exists(path):
            continue
        try:
            out = subprocess.run([path, "--version"], capture_output=True,
                                 timeout=10).stdout.decode("utf-8", "replace")
        except OSError:
            continue
        if "GNU grep" in out:
            return os.path.realpath(path), out.splitlines()[0]
    sys.exit("错误：未找到经身份验证的 GNU grep 参照程序（探测过：%s）"
             % ", ".join(c for c in candidates if c))


def main():
    argv = sys.argv[1:]
    use_bin = None
    if argv and argv[0] == "--bin":
        if len(argv) < 2:
            sys.exit("--bin 需要一个路径参数")
        use_bin = argv[1]
        argv = argv[2:]
    if use_bin is not None:
        # 子进程在独立临时目录中运行，必须用绝对路径
        use_bin = os.path.abspath(use_bin)
        if not os.path.exists(use_bin):
            sys.exit(f"错误：待测二进制不存在：{use_bin}")
        target, version = use_bin, "被测二进制"
    else:
        target, version = find_reference()
    ref = target
    with open(FIXTURES, "rb") as f:
        cases = json.load(f)
    env = {
        "LC_ALL": "C",
        "TERM": "dumb",
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
    }
    failed = 0
    tmp = tempfile.mkdtemp(prefix="grep-fixtures-")
    try:
        for cid, argv, stdin, want_out, want_err, want_rc in cases:
            # 确认临时目录中不存在名为 absent 的文件
            assert not os.path.exists(os.path.join(tmp, "absent"))
            argv_b = [a.encode("utf-8") for a in argv]
            proc = subprocess.run([ref.encode()] + argv_b, cwd=tmp,
                                  input=stdin.encode("utf-8"),
                                  stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE, env=env,
                                  timeout=30)
            got_out = proc.stdout.decode("utf-8", "replace")
            got_err = proc.stderr.decode("utf-8", "replace")
            ok = (got_out == want_out and got_err == want_err
                  and proc.returncode == want_rc)
            status = "PASS" if ok else "FAIL"
            if not ok:
                failed += 1
            print("%s %s argv=%r" % (status, cid, argv))
            if not ok:
                print("  期望 stdout=%r stderr=%r exit=%d"
                      % (want_out, want_err, want_rc))
                print("  实际 stdout=%r stderr=%r exit=%d"
                      % (got_out, got_err, proc.returncode))
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    print("参照: %s (%s)；共 %d 例，失败 %d 例" % (ref, version, len(cases), failed))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())