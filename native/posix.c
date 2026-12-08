/* Bridge to glibc's length-delimited regular-expression API. The syntax and
   layout of regex_t are defined by the target C library, not replicated in Rust. */
#define _GNU_SOURCE
#include <regex.h>
#include <stdlib.h>
#include <limits.h>
#include <stdint.h>

void *rg_compile(const unsigned char *pattern, size_t bytes, int extended,
                 int fold, const char **error) {
    regex_t *rx = calloc(1, sizeof *rx);
    if (!rx) { *error = "Memory exhausted"; return NULL; }
    reg_syntax_t syntax = extended ? RE_SYNTAX_EGREP : RE_SYNTAX_GREP;
    reg_syntax_t old = re_set_syntax((syntax & ~RE_NEWLINE_ALT) | (fold ? RE_ICASE : 0));
    *error = re_compile_pattern((const char *)pattern, bytes, rx);
    re_set_syntax(old);
    if (*error) { regfree(rx); free(rx); return NULL; }
    rx->newline_anchor = 0;
    return rx;
}

int rg_find(regex_t *rx, const unsigned char *data, size_t n, size_t start, size_t limit, size_t *span) {
    if (n > INT_MAX) return -3;
    if (start > limit || limit > n) return -2;
    int pos = re_search_2(rx, "", 0, (const char *)data, (int)n, (int)start, (int)(limit-start), NULL, (int)limit);
    if (pos < 0) return pos;
    int len = re_match_2(rx, "", 0, (const char *)data,(int)n,pos,NULL,(int)limit);
    if (len < 0) return len;
    span[0]=(size_t)pos; span[1]=(size_t)pos+len; return 0;
}
void rg_free(regex_t *rx) { regfree(rx); free(rx); }
