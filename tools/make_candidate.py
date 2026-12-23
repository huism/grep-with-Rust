#!/usr/bin/env python3
"""候选构建（M5-T6）：**授权前只生成候选，不发布**（GREP_PROMPT §7/§9）。

产物（全部位于 `dist/`，已 gitignore——不入库）：
  dist/grep-rs-<version>-<triple>/            暂存目录（bin + 文档 + 依赖清单）
  dist/grep-rs-<version>-<triple>.tar.gz      按系统架构命名的压缩包
  dist/sha256sums.txt                         校验值（压缩包 + 二进制）

步骤：版本/triple 获取 → release 构建（可 --skip-build 跳过）→ 暂存组装 →
tar 打包 → sha256 → 冒烟（解压至隔离临时目录，`verify_fixtures.py --bin`
18 例复核解压出的二进制 + 基本命中/未命中/退出码）。

矩阵冒烟说明：本脚本只冒烟**本机架构**；其余架构（aarch64-linux、
macOS arm64/intel）的矩阵冒烟归 CI（首跑待实测）或等价硬件——单独编译
结果不能证明运行行为（GREP_PROMPT §7）。

用法（仓库根目录）：
    python3 tools/make_candidate.py [--triple TRIPLE] [--skip-build]
退出码：0 = 候选生成并冒烟通过。
"""

import argparse
import hashlib
import os
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), os.pardir))
DIST = os.path.join(ROOT, "dist")

# 候选包内文档（依赖清单 = Cargo.lock + THIRD-PARTY.md + cargo tree 输出）
DOCS = [
    "LICENSE",
    "README.md",
    "CHANGELOG.md",
    "THIRD-PARTY.md",
    "man/grep-rs.1",
    "docs/COMPATIBILITY.md",
    "docs/PERFORMANCE.md",
]


def package_version() -> str:
    text = open(os.path.join(ROOT, "Cargo.toml")).read()
    m = re.search(r'\[package\][^[]*?version\s*=\s*"([^"]+)"', text)
    if not m:
        print("error: 无法从 Cargo.toml 解析 [package] version", file=sys.stderr)
        sys.exit(2)
    return m.group(1)


def host_triple() -> str:
    out = subprocess.run(["rustc", "-Vv"], capture_output=True, text=True).stdout
    m = re.search(r"^host:\s*(\S+)", out, re.M)
    if not m:
        print("error: 无法从 rustc -Vv 解析 host triple", file=sys.stderr)
        sys.exit(2)
    return m.group(1)


def sha256_file(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def main() -> int:
    ap = argparse.ArgumentParser(description="候选构建（授权前只生成候选）")
    ap.add_argument("--triple", help="目标 triple（默认本机 host triple）")
    ap.add_argument("--skip-build", action="store_true", help="跳过 release 构建")
    args = ap.parse_args()

    version = package_version()
    triple = args.triple or host_triple()
    name = f"grep-rs-{version}-{triple}"
    stage = os.path.join(DIST, name)
    tarball = os.path.join(DIST, f"{name}.tar.gz")

    os.makedirs(DIST, exist_ok=True)
    if os.path.exists(stage):
        shutil.rmtree(stage)
    if os.path.exists(tarball):
        os.remove(tarball)

    # 1. release 构建（候选二进制来源）
    if not args.skip_build:
        r = subprocess.run(["cargo", "build", "--locked", "--release"], cwd=ROOT)
        if r.returncode != 0:
            print("error: release 构建失败", file=sys.stderr)
            return 2
    binary = os.path.join(ROOT, "target", "release", "grep-rs")
    if not os.path.exists(binary):
        print(f"error: 缺少 {binary}", file=sys.stderr)
        return 2

    # 2. 暂存组装
    os.makedirs(os.path.join(stage, "bin"))
    shutil.copy2(binary, os.path.join(stage, "bin", "grep-rs"))
    for rel in DOCS:
        src = os.path.join(ROOT, rel)
        if not os.path.exists(src):
            print(f"error: 缺少文档 {rel}", file=sys.stderr)
            return 2
        dst = os.path.join(stage, rel)
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        shutil.copy2(src, dst)
    shutil.copy2(os.path.join(ROOT, "Cargo.lock"), os.path.join(stage, "Cargo.lock"))
    tree = subprocess.run(
        ["cargo", "tree", "--locked", "--workspace"], cwd=ROOT,
        capture_output=True, text=True,
    )
    if tree.returncode != 0:
        print("error: cargo tree 失败", file=sys.stderr)
        return 2
    with open(os.path.join(stage, "cargo-tree.txt"), "w") as f:
        f.write(tree.stdout)
    with open(os.path.join(stage, "CHECKSUMS"), "w") as f:
        f.write(f"{sha256_file(binary)}  bin/grep-rs\n")

    # 3. tar 打包（按系统架构命名）
    r = subprocess.run(["tar", "-czf", tarball, "-C", DIST, name], cwd=ROOT)
    if r.returncode != 0:
        print("error: tar 打包失败", file=sys.stderr)
        return 2

    # 4. 校验值（压缩包 + 二进制）
    with open(os.path.join(DIST, "sha256sums.txt"), "w") as f:
        f.write(f"{sha256_file(tarball)}  {os.path.basename(tarball)}\n")
        f.write(f"{sha256_file(binary)}  {name}/bin/grep-rs\n")

    # 5. 冒烟：解压至隔离临时目录 → fixtures --bin 复核 + 基本行为
    with tempfile.TemporaryDirectory(prefix="grep-rs-cand-") as tmp:
        r = subprocess.run(["tar", "-xzf", tarball, "-C", tmp])
        if r.returncode != 0:
            print("error: 解压失败", file=sys.stderr)
            return 2
        extracted = os.path.join(tmp, name, "bin", "grep-rs")
        r = subprocess.run(
            [sys.executable, os.path.join(ROOT, "tools", "verify_fixtures.py"),
             "--bin", extracted],
            cwd=ROOT, capture_output=True, text=True,
        )
        tail = [ln for ln in r.stdout.splitlines() if ln.startswith(("PASS", "FAIL"))]
        n_fail = sum(1 for ln in tail if ln.startswith("FAIL"))
        print(f"冒烟 fixtures --bin（解压二进制）：{len(tail)} 例，失败 {n_fail}")
        if r.returncode != 0 or n_fail:
            print(r.stdout[-2000:], file=sys.stderr)
            return 2
        # 基本行为抽查（合成数据，隔离临时目录）
        with tempfile.TemporaryDirectory() as d2:
            data = os.path.join(d2, "data.txt")
            with open(data, "w") as f:
                f.write("abc\nabd\nxyz\n")
            for cmd_args, exp_rc, exp_out in (
                (["-E", "ab", "data.txt"], 0, "abc\nabd\n"),
                (["q", "data.txt"], 1, ""),
            ):
                p = subprocess.run([extracted] + cmd_args, cwd=d2,
                                   capture_output=True, text=True,
                                   env={"LC_ALL": "C", "PATH": "/usr/bin:/bin"})
                if p.returncode != exp_rc or p.stdout != exp_out:
                    print(f"error: 基本抽查失败 {cmd_args}: rc={p.returncode} "
                          f"out={p.stdout!r}", file=sys.stderr)
                    return 2
        print("冒烟基本行为：命中/未命中/退出码 通过")

    print(f"候选已生成（未发布）：\n  {tarball}\n  {os.path.join(DIST, 'sha256sums.txt')}")
    return 0


if __name__ == "__main__":
    sys.exit(main())