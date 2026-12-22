/* native/posix.c — grep-rs 的 POSIX regex C 垫片。
 *
 * 为什么需要垫片：regex_t / regoff_t 的布局随平台变化（本机 glibc
 * x86_64 实测 sizeof(regex_t)=64、sizeof(regoff_t)=4；macOS/FreeBSD 未实测），
 * Rust 侧不依赖这些布局，只接触不透明指针。REG_STARTEND 的输入/输出约定
 * 也在本文件集中处理（glibc 实测：rm_so=起始偏移、rm_eo=绝对终点偏移，
 * 返回偏移为绝对值；范围可含内嵌 NUL）。
 *
 * 安全不变量（unsafe 边界说明）：
 * - grs_re_new：calloc 清零句柄；失败返回 NULL。
 * - grs_re_free：先 regfree 再 free；NULL 安全；句柄由 Rust 侧唯一所有权
 *   （Drop）保证恰好释放一次。
 * - grs_re_compile：pattern 必须是 NUL 结尾的字节串；Rust 侧在调用前
 *   拒绝含内嵌 NUL 的模式（该差异已登记：GNU 支持模式内嵌 NUL，见
 *   docs/COMPATIBILITY.md D6）。regcomp 不保留 pattern 指针（同步调用）。
 * - grs_re_exec_range：buf 指向调用方持有的缓冲，[from, to) 为搜索范围
 *   （绝对偏移，to <= buf_len）；regexec 同步调用、不保留指针；范围外
 *   字节不参与匹配。Rust 侧保证 buf 在调用期间存活且 to <= buf_len。
 *   为规避平台对“缓冲必须 NUL 结尾”的潜在要求，Rust 侧始终传入带
 *   NUL 哨兵的复制缓冲。
 * - grs_re_error：向 buf 写入至多 bufsize 字节（含 NUL 结尾）；返回
 *   regerror 需要的长度（可能大于 bufsize，此时截断）。
 * - 单线程假设：grep-rs 当前单线程运行，句柄不跨线程共享；
 *   Rust 侧以此为基础声明 Send（见 engine/posix.rs 的 unsafe impl）。
 */
#include <regex.h>
#include <stdlib.h>

typedef struct {
    regex_t re;
} grs_re;

grs_re *grs_re_new(void) {
    return (grs_re *) calloc(1, sizeof(grs_re));
}

void grs_re_free(grs_re *re) {
    if (re != NULL) {
        regfree(&re->re);
        free(re);
    }
}

/* 返回 0 成功；非 0 为 POSIX 错误码（REG_BADPAT 等），-1 表示空参数。
 * extended/icase 由 Rust 侧传入，REG_EXTENDED/REG_ICASE 常量取自本平台的
 * <regex.h>（各平台数值可能不同，如 REG_NOSUB glibc=8、FreeBSD=4，
 * 故不在 Rust 侧硬编码）。 */
int grs_re_compile(grs_re *re, const char *pattern, int extended, int icase) {
    int cflags = 0;
    if (re == NULL || pattern == NULL) {
        return -1;
    }
    if (extended) {
        cflags |= REG_EXTENDED;
    }
    if (icase) {
        cflags |= REG_ICASE;
    }
    return regcomp(&re->re, pattern, cflags);
}

/* 在 buf 的 [from, to) 范围内搜索（REG_STARTEND）。
 * 返回 0 命中（so/eo 出参为绝对偏移）、REG_NOMATCH 未命中、-1 参数错误。 */
int grs_re_exec_range(grs_re *re, const char *buf, size_t buf_len,
                      size_t from, size_t to, int eflags,
                      long long *so, long long *eo) {
    regmatch_t pm;
    int rc;

    if (re == NULL || buf == NULL || from > to || to > buf_len) {
        return -1;
    }
    pm.rm_so = (regoff_t) from;
    pm.rm_eo = (regoff_t) to;
    rc = regexec(&re->re, buf, 1, &pm, eflags | REG_STARTEND);
    if (rc == 0 && so != NULL && eo != NULL) {
        *so = (long long) pm.rm_so;
        *eo = (long long) pm.rm_eo;
    }
    return rc;
}

/* 返回 regerror 需要的缓冲长度；buf 可为 NULL（仅查询长度）。 */
size_t grs_re_error(grs_re *re, int code, char *buf, size_t bufsize) {
    if (buf == NULL || bufsize == 0) {
        return regerror(code, re == NULL ? NULL : &re->re, NULL, 0);
    }
    return regerror(code, re == NULL ? NULL : &re->re, buf, bufsize);
}