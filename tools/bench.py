#!/usr/bin/env python3
"""性能基准（M5-T4，GREP_PROMPT 第 6/8 节）：本方 release 二进制 vs 参照
GNU grep 的对照测量。安全边界：全部数据为隔离临时目录中的合成数据，
不扫描真实目录、不读真实设备。

工作负载（ROADMAP M5-T4 条目：大文件/超长记录/多模式/密集命中/上下文
内存有界 + release 对比 GNU + 着色区间逐记录重算开销登记项）：
  large-miss      64MB 多行文件、未命中模式（全扫描下界）
  large-count     同文件、命中模式 + -c（全扫描 + 计数；捕获输出比对）
  long-record     1MB 单行、未命中（超长记录扫描）
  multi-pattern   10MB、100 模式 -f + -c（模式集编译与匹配；比对计数）
  dense-count     25MB 全行命中 + -c（逐行匹配吞吐；比对计数）
  context-memory  10MB、-C 1000、5 处标记（上下文窗口内存有界性；RSS）
  color-overhead  5MB 密集命中、--color=always vs 无色（SGR 重算开销）

测量：每工作负载 × 每二进制 × N 次（默认 3）；墙钟取中位/最小/最大
（波动）；峰值 RSS 用 /proc/<pid>/status VmHWM 轮询（~2ms 间隔；内核
高水位——短进程可能欠采样，报告标注）。-c 类工作负载捕获 stdout 逐字节
比对 GNU vs 本方（规模下的正确性顺带验证）；其余工作负载 stdout 置
DEVNULL（避免管道读取偏置时序），仅比对退出码。

环境：LC_ALL=C、清除 GREP_OPTIONS、TERM=dumb（与差分 harness 一致）。
参照：/usr/bin/grep（校验 --version 含 "GNU grep"；禁止 PATH 裸 grep）。

用法（仓库根目录）：
    python3 tools/bench.py [--runs N] [--quick] [--out REPORT.md]
退出码：0 = 全部工作负载双端行为一致；2 = 发现不一致（基准同时是
规模级等价抽查）。
"""

import argparse
import os
import shutil
import subprocess
import sys
import tempfile
import time

# ---- 工作负载规模（--quick 减半）----

SIZES = {
    "large_mb": 64,
    "long_record_mb": 1,
    "multi_mb": 10,
    "dense_mb": 25,
    "context_mb": 10,
    "color_mb": 5,
}

OURS = os.path.join(os.path.dirname(__file__), os.pardir, "target", "release", "grep-rs")
REF_GREP = "/usr/bin/grep"

WORDS = b"alpha beta gamma delta epsilon zeta eta theta\n"


def quick_sizes():
    return {k: max(1, v // 2) for k, v in SIZES.items()}


# ---- 夹具生成（合成数据；全部写入隔离临时目录）----


def gen_large(path: str, size_mb: int) -> int:
    """循环词表多行文件；返回行数（近似）。"""
    chunk = WORDS * (1024 * 1024 // len(WORDS))
    total = size_mb * 1024 * 1024
    lines_per_chunk = chunk.count(b"\n")
    with open(path, "wb") as f:
        written = 0
        while written < total:
            f.write(chunk)
            written += len(chunk)
    return lines_per_chunk * (total // len(chunk))


def gen_dense(path: str, size_mb: int, line: bytes) -> None:
    chunk = line * (1024 * 1024 // len(line))
    total = size_mb * 1024 * 1024
    with open(path, "wb") as f:
        written = 0
        while written < total:
            f.write(chunk)
            written += len(chunk)


def gen_multi(path: str, pats_path: str, size_mb: int) -> None:
    """100 模式（w000..w099）；10% 行含一个模式词，其余 filler。"""
    with open(pats_path, "wb") as f:
        for i in range(100):
            f.write(b"w%03d\n" % i)
    line_hit = b"line %d hit w%03d filler words here\n"
    filler = b"line filler plain text without any pattern words\n"
    total = size_mb * 1024 * 1024
    written = 0
    i = 0
    with open(path, "wb") as f:
        while written < total:
            if i % 10 == 0:
                b = line_hit % (i, i % 100)
            else:
                b = filler
            f.write(b)
            written += len(b)
            i += 1


def gen_long(path: str, size_mb: int) -> None:
    with open(path, "wb") as f:
        f.write(b"x" * (size_mb * 1024 * 1024))
        f.write(b"\n")


def gen_context(path: str, size_mb: int, markers: list) -> None:
    """多行文件；markers = 行号列表（0 基），该行含唯一标记词。"""
    line = b"plain ordinary line content here\n"
    mark = b"plain ordinary line zzmarker content here\n"
    total = size_mb * 1024 * 1024
    written = 0
    i = 0
    mset = set(markers)
    with open(path, "wb") as f:
        while written < total:
            b = mark if i in mset else line
            f.write(b)
            written += len(b)
            i += 1


# ---- 测量 ----


def run_once(binary: str, args: list, cwd: str, env: dict, capture: bool, rss: bool):
    """单次运行：返回 (墙钟秒, 退出码, stdout 或 None, VmHWM KB 或 0)。"""
    t0 = time.monotonic()
    p = subprocess.Popen(
        [binary] + args,
        cwd=cwd,
        env=env,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE if capture else subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    hwm = 0
    status = f"/proc/{p.pid}/status"
    if rss:
        while p.poll() is None:
            try:
                with open(status) as f:
                    for ln in f:
                        if ln.startswith("VmHWM:"):
                            v = int(ln.split()[1])
                            if v > hwm:
                                hwm = v
                            break
            except (FileNotFoundError, ProcessLookupError):
                break
            time.sleep(0.002)
    out = p.communicate()[0] if capture else None
    if not capture:
        p.wait()  # 回收子进程（poll 已 reap 时立即返回）
    dt = time.monotonic() - t0
    return dt, p.returncode, out, hwm


def stats(values):
    s = sorted(values)
    n = len(s)
    med = s[n // 2] if n % 2 else (s[n // 2 - 1] + s[n // 2]) / 2
    return med, s[0], s[-1]


# ---- 工作负载定义 ----


def workloads(sizes):
    """返回 [(名称, 说明, setup(dir), args, capture, rss)]。"""
    w = []

    def setup_large(d):
        p = os.path.join(d, "large.txt")
        gen_large(p, sizes["large_mb"])
        return p

    w.append((
        "large-miss",
        f"{sizes['large_mb']}MB 多行、未命中模式（全扫描）",
        setup_large, ["zzzq-no-such-pattern", "{input}"], False, True,
    ))
    w.append((
        "large-count",
        f"同文件、'epsilon' 命中 + -c（计数比对）",
        setup_large, ["-c", "epsilon", "{input}"], True, True,
    ))

    def setup_long(d):
        p = os.path.join(d, "long.txt")
        gen_long(p, sizes["long_record_mb"])
        return p

    w.append((
        "long-record",
        f"{sizes['long_record_mb']}MB 单行、未命中（超长记录）",
        setup_long, ["zzzq-no-such-pattern", "{input}"], False, True,
    ))

    def setup_multi(d):
        inp = os.path.join(d, "multi.txt")
        pats = os.path.join(d, "pats.txt")
        gen_multi(inp, pats, sizes["multi_mb"])
        return inp

    w.append((
        "multi-pattern",
        f"{sizes['multi_mb']}MB、100 模式 -f + -c（计数比对）",
        setup_multi, ["-f", "pats.txt", "-c", "{input}"], True, False,
    ))

    def setup_dense(d):
        p = os.path.join(d, "dense.txt")
        gen_dense(p, sizes["dense_mb"], b"matchline matchline\n")
        return p

    w.append((
        "dense-count",
        f"{sizes['dense_mb']}MB 全行命中 + -c（吞吐；计数比对）",
        setup_dense, ["-c", "matchline", "{input}"], True, False,
    ))

    def setup_context(d):
        p = os.path.join(d, "ctx.txt")
        # 标记行号：文件约 10MB/38B ≈ 27 万行——每 ~5 万行一处
        gen_context(p, sizes["context_mb"], [50000, 100000, 150000, 200000, 250000])
        return p

    w.append((
        "context-memory",
        f"{sizes['context_mb']}MB、-C 1000、5 标记（窗口内存有界；RSS）",
        setup_context, ["-C", "1000", "zzmarker", "{input}"], False, True,
    ))

    def setup_color(d):
        p = os.path.join(d, "color.txt")
        gen_dense(p, sizes["color_mb"], b"colorline text here\n")
        return p

    w.append((
        "color-plain",
        f"{sizes['color_mb']}MB 密集命中（无颜色基线）",
        setup_color, ["colorline", "{input}"], False, False,
    ))
    w.append((
        "color-always",
        f"同文件 --color=always（SGR 逐记录重算开销）",
        setup_color, ["--color=always", "colorline", "{input}"], False, False,
    ))
    return w


# ---- 主流程 ----


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--runs", type=int, default=3, help="每工作负载重复次数（默认 3）")
    ap.add_argument("--quick", action="store_true", help="规模减半（快速冒烟）")
    ap.add_argument("--out", help="报告 markdown 输出路径（默认 stdout）")
    args = ap.parse_args()

    sizes = quick_sizes() if args.quick else SIZES
    ours = os.path.abspath(OURS)
    if not os.path.exists(ours):
        print(f"error: 缺少 release 构建 {ours}（先 cargo build --locked --release）",
              file=sys.stderr)
        return 2
    # 参照身份校验（与差分 harness 同约定）
    ver = subprocess.run([REF_GREP, "--version"], capture_output=True, text=True).stdout
    if "GNU grep" not in ver:
        print(f"error: 参照 {REF_GREP} 不是 GNU grep（禁止用 PATH 裸 grep 作基线）",
              file=sys.stderr)
        return 2

    env = {"LC_ALL": "C", "TERM": "dumb", "PATH": os.environ.get("PATH", "/usr/bin:/bin")}
    root = tempfile.mkdtemp(prefix="grep-rs-bench-")
    lines_out = []
    mismatches = 0
    try:
        plat = subprocess.run(["uname", "-smr"], capture_output=True, text=True).stdout.strip()
        lines_out.append("# 性能基准原始输出（tools/bench.py）")
        lines_out.append("")
        lines_out.append(f"- 平台：{plat}；runs={args.runs}"
                         f"{'（quick：规模减半）' if args.quick else ''}")
        lines_out.append(f"- 本方：{ours}（release）；参照：{REF_GREP}（GNU grep）")
        lines_out.append("- 方法：墙钟中位/最小/最大；RSS=/proc VmHWM 轮询（短进程可能欠采样）；"
                         "-c 类工作负载捕获 stdout 逐字节比对，其余 DEVNULL 仅比对退出码。")
        lines_out.append("")
        for name, desc, setup, wargs, capture, rss in workloads(sizes):
            d = os.path.join(root, name)
            os.makedirs(d, exist_ok=True)
            inp = setup(d)
            wargs = [a.replace("{input}", inp) for a in wargs]
            per = {}
            outs = {}
            rcs = {}
            for binary, tag in ((ours, "ours"), (REF_GREP, "gnu")):
                dts, hwcs = [], []
                for _ in range(args.runs):
                    dt, rc, out, hwm = run_once(binary, wargs, d, env, capture, rss)
                    dts.append(dt)
                    hwcs.append(hwm)
                    if capture and out is not None:
                        outs.setdefault(tag, out)
                    rcs.setdefault(tag, rc)
                per[tag] = (stats(dts), max(hwcs))
            # 行为一致核对（规模级等价抽查）
            eq_rc = rcs.get("ours") == rcs.get("gnu")
            eq_out = (not capture) or (outs.get("ours") == outs.get("gnu"))
            ok = eq_rc and eq_out
            if not ok:
                mismatches += 1
            mark = "一致" if ok else "**不一致**"
            o_med, o_min, o_max = per["ours"][0]
            g_med, g_min, g_max = per["gnu"][0]
            ratio = o_med / g_med if g_med > 0 else float("inf")
            lines_out.append(f"## {name} —— {desc}")
            lines_out.append("")
            lines_out.append(f"行为：{mark}（rc ours={rcs.get('ours')} gnu={rcs.get('gnu')}"
                             + ("；stdout 逐字节一致" if capture and eq_out else "")
                             + ("）" if not capture else "）"))
            lines_out.append("")
            lines_out.append("| 二进制 | 墙钟中位 (s) | 最小 | 最大 | 峰值 RSS (MB) |")
            lines_out.append("| --- | --- | --- | --- | --- |")
            lines_out.append(f"| grep-rs | {o_med:.3f} | {o_min:.3f} | {o_max:.3f} "
                             f"| {per['ours'][1] / 1024:.1f} |")
            lines_out.append(f"| GNU grep | {g_med:.3f} | {g_min:.3f} | {g_max:.3f} "
                             f"| {per['gnu'][1] / 1024:.1f} |")
            lines_out.append("")
            lines_out.append(f"比值（ours/gnu 中位）：**{ratio:.2f}×**")
            lines_out.append("")
            shutil.rmtree(d, ignore_errors=True)
    finally:
        shutil.rmtree(root, ignore_errors=True)

    text = "\n".join(lines_out)
    if args.out:
        with open(args.out, "w") as f:
            f.write(text + "\n")
        print(f"报告已写入 {args.out}")
    else:
        print(text)
    if mismatches:
        print(f"error: {mismatches} 个工作负载双端行为不一致", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())