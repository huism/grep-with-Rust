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
 * 故不在 Rust 侧硬编码）。
 *
 * Apple 平台额外置 REG_ENHANCED（0400）：对齐参照程序 Apple grep
 * （BSD grep 2.6.0-FreeBSD，源码 apple-oss-distributions/text_cmds
 * grep.c：Apple 平台 cflags 基含 REG_ENHANCED）。实测（enh 探针电池）：
 * - ERE 反向引用 `(ab)\1` 需 ENH（否则 `\1` 为八进制转义 0x01）；
 * - BRE 反向引用本平台原生支持（ENH 前后一致）；
 * - 错误文案与区间上限（255）ENH 前后全表一致；
 * - ENH 另引入惰性量词 `a{1,2}?`、`\s`、`\b` 词边界等扩展——这正是
 *   Apple grep 自身行为（与 GNU 的分歧属平台差异，登记于
 *   docs/COMPATIBILITY.md，非本垫片引入的偏差）。
 *
 * Apple 平台另置 REG_NEWLINE（批次 AA-2）：参照程序基 cflags 即
 * `REG_NOSUB | REG_NEWLINE`（grep.c:73）——REG_NOSUB 仅影响子表达式
 * 报告、不影响匹配语义（本方恒经 STARTEND 取区间），不采；REG_NEWLINE
 * 语义（regex(3) 手册 + probe-aa2 -z 电池实测）：`.` 与 `[^...]` 不匹配
 * `\n`；`^`/`$` 除正常功能外还在串内 `\n` 后/前匹配空串。行模式记录已
 * 去尾随定界符（不含 `\n`，无可观察差异）；-z 模式记录可含内嵌 `\n`
 * ——对齐 Apple grep（Linux/glibc 路径不置，GNU 模型零改动）。 */
int grs_re_compile(grs_re *re, const char *pattern, int extended, int icase) {
    int cflags = 0;
    if (re == NULL || pattern == NULL) {
        return -1;
    }
#if defined(__APPLE__)
    cflags |= REG_NEWLINE;
# ifdef REG_ENHANCED
    cflags |= REG_ENHANCED;
# endif
#endif
    if (extended) {
        cflags |= REG_EXTENDED;
    }
    if (icase) {
        cflags |= REG_ICASE;
    }
    return regcomp(&re->re, pattern, cflags);
}

#if defined(__APPLE__)
/* 批次 AA-3（Apple only）：字面模式编译验证。
 * Apple grep -F 经系统 regcomp（grep.c:744-757——macOS SDK <regex.h> 定义
 * REG_NOSPEC=0020、REG_LITERAL=REG_NOSPEC；WITH_INTERNAL_NOSPEC 未定义 →
 * regcomp 循环恒执行，grep.c:774-786）：cflags 基 = REG_NOSUB | REG_NEWLINE
 * （grep.c:73）+ REG_NOSPEC（+ REG_ICASE 若 -i）。多字节 locale 非法 UTF-8
 * 模式 → regcomp 失败 → errx(2, regerror 文案)（probe-aa3 实测："illegal
 * byte sequence" rc2；C locale 字节恒有效 → rc0 字面匹配）。
 * -o/-w/-x 清 REG_NOSUB（grep.c:586/625/629）只影响子表达式报告、不影响
 * 编码有效性，验证侧不复现。返回 regcomp 错误码（0 = 有效，成功即 regfree）；
 * 文案由 Rust 侧经 grs_re_error(NULL, code) 取（与 Apple 的 regerror 调用
 * 同源——不硬编码）。 */
int grs_re_fixed_check(const char *pattern, int icase) {
    regex_t re;
    int cflags;
    int rc;
    if (pattern == NULL) {
        return -1;
    }
    cflags = REG_NOSUB | REG_NEWLINE;
#if defined(REG_NOSPEC)
    cflags |= REG_NOSPEC;
#elif defined(REG_LITERAL)
    cflags |= REG_LITERAL;
#endif
    if (icase) {
        cflags |= REG_ICASE;
    }
    rc = regcomp(&re, pattern, cflags);
    if (rc == 0) {
        regfree(&re);
    }
    return rc;
}
#endif /* __APPLE__ */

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
/* ---------------------------------------------------------------------------
 * M4-T2：locale/Unicode 辅助（词构成、大小写折叠、编码校验）。
 * 语义对齐 GNU grep 3.11 源码：lib/dfa.c buf_has_encoding_errors
 * （imbrlen 任意负返回即编码错）、lib/localeinfo.c case_folded_counterparts
 * （towupper/towlower）；全部经 libc locale 接口（进程 setlocale 已在
 * 启动时接线，库层不改变全局状态）。
 * ------------------------------------------------------------------------- */
#include <wchar.h>
#include <wctype.h>
#include <string.h>

/* 整段编码校验：GNU buf_has_encoding_errors 语义——imbrlen 序列中任一
 * 负返回（EILSEQ 非法序列 / EINVAL 截断）即整体为编码错误。
 * **单字节 locale（MB_CUR_MAX == 1）恒有效**——GNU 实测：C locale 下
 * ≥0x80 行原样发出、无消息（unibyte 路径不检查；en_US.utf8/C.utf8 下
 * 同字节触发抑制+消息，probeL5 实测）。
 * 返回 1 = 全部有效；0 = 存在编码错误。 */
int grs_line_valid(const char *buf, size_t len) {
    mbstate_t st;
    size_t off = 0;
    if (buf == NULL || len == 0) {
        return 1;
    }
    if (MB_CUR_MAX <= 1) {
        return 1;
    }
    memset(&st, 0, sizeof st);
    while (off < len) {
        wchar_t wc;
        size_t n = mbrtowc(&wc, buf + off, len - off, &st);
        if (n == (size_t) -1 || n == (size_t) -2) {
            return 0;
        }
        if (n == 0) {
            /* 移位状态完成（UTF-8 系不会发生；防御性前进避免死循环） */
            off += 1;
            continue;
        }
        off += n;
    }
    return 1;
}

/* 字符词构成判定（GNU dfa.c「Word-constituent characters are those that
 * satisfy iswalnum, plus '_'」；编码错误 → 0 非词）。s/n 为字符起始字节
 * 段（n 可大于字符实际长度——mbrtowc 只解码首字符）。
 * 返回 1 = 词构成；0 = 非词或非法编码。 */
int grs_char_word(const char *s, size_t n) {
    mbstate_t st;
    wchar_t wc;
    size_t r;
    if (s == NULL || n == 0) {
        return 0;
    }
    memset(&st, 0, sizeof st);
    r = mbrtowc(&wc, s, n, &st);
    if (r == (size_t) -1 || r == (size_t) -2 || r == 0) {
        return 0;
    }
    return (iswalnum(wc) || wc == L'_') ? 1 : 0;
}

/* 当前 locale 是否多字节（MB_CUR_MAX > 1）。词构成/折叠的路径选择用：
 * 单字节 locale 下 GNU unibyte 路径逐字节判定（与本方逐字节等价）。 */
int grs_locale_multibyte(void) {
    return MB_CUR_MAX > 1 ? 1 : 0;
}

/* 大小写折叠原语（GNU case_folded_counterparts 用 towupper/towlower；
 * lonesome 表与组合算法在 Rust 侧 uni.rs，源码数据一致）。
 * 入参/返回为码点（int，WEOF=-1 原样透传语义由调用方保证）。 */
int grs_towupper(int c) { return (int) towupper((wint_t) c); }
int grs_towlower(int c) { return (int) towlower((wint_t) c); }

/* 解码首字符：*wc_out 收码点、*len_out 收字节长度。
 * 返回 0 = 成功；-1 = 非法序列（EILSEQ）；-2 = 截断/不完整（EINVAL）。 */
int grs_wc_at(const char *s, size_t n, int *wc_out, size_t *len_out) {
    mbstate_t st;
    wchar_t wc;
    size_t r;
    if (s == NULL || n == 0) {
        return -2;
    }
    memset(&st, 0, sizeof st);
    r = mbrtowc(&wc, s, n, &st);
    if (r == (size_t) -1) {
        return -1;
    }
    if (r == (size_t) -2 || r == 0) {
        return -2;
    }
    *wc_out = (int) wc;
    *len_out = r;
    return 0;
}
