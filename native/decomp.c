/* decomp.c — Apple 输入解压垫片（批次 AA-5）。
 *
 * 逐行复刻 Apple grep（BSD 2.6.0-FreeBSD，Apple 修订）file.c 的
 * grep_open/grep_refill 解压语义：
 *   - gzip（-Z）：gzdopen + gzread；非 gzip 数据 gzread 原样直通
 *     （file.c L118-120 注释语义，probe-aa5 实测含 NUL 亦原样返回）；
 *   - bzip2（-J）：BZ2_bzdopen + BZ2_bzRead；魔数错（BZ_DATA_ERROR_MAGIC）
 *     → BZ2_bzReadClose + lseek(fd,0) + 本句柄后续恒 plain read（粘滞回落，
 *     file.c L95-96/L116-130）；lseek 失败（管道 ESPIPE）→ -1；
 *   - xz（-X）：lzma_stream_decoder(UINT64_MAX, LZMA_CONCATENATED)——
 *     多流透明续接；
 *   - lzma（-M）：lzma_alone_decoder(UINT64_MAX)——无 CONCATENATED；
 *   - refill 循环：read → lzma_code（EOF 时 LZMA_FINISH）；库错误 → -1
 *     （静默截断或 open 失败，取决于是否早 refill）；STREAM_END 后再
 *     FINISH 返回 STREAM_END（良性，abi_probe 实测）→ 无尾换行尾行存活。
 *
 * fd 为借用：Rust 侧 std::fs::File 拥有 close（Drop 顺序保证垫片先释放、
 * fd 后关闭）。与 Apple grep_close 一致：不调库级清理（gzFile/BZFILE/
 * lzma internal 随进程生命周期泄漏——Apple 自身同样泄漏，无可观察差异；
 * 且 gzclose/BZ2_bzReadClose 语义涉及 fd，规避双 close 风险）。
 *
 * errno 协议：库错误路径（lzma_code/gzread/BZ2_bzRead 非 syscall 错误）
 * 不触碰 errno——与 Apple 一致（warn 打印调用点残值；probe-aa5 实测
 * Apple 单文件场景 errno=0 → "Undefined error: 0"）。syscall 错误
 * （read EISDIR、lseek ESPIPE）由内核自然置位。
 *
 * SDK 无 lzma.h → 自声明 liblzma ABI：布局取自 XZ 5.8.4 lzma/base.h
 * （append-only 稳定；旧版库只写已知前缀字段，超集声明安全），经
 * /tmp/grs-probe-aa5/abi_probe 对系统 liblzma 实测验证（xz/lzma-alone/
 * gz/bz2 全解出 + post-end 行为确认）。zlib.h/bzlib.h 用 SDK 头文件。
 */
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <errno.h>
#include <zlib.h>
#include <bzlib.h>

/* ---- 自声明 liblzma ABI（SDK 无 lzma.h） ---- */
typedef uint32_t lzma_ret;
typedef uint32_t lzma_action;
typedef enum { LZMA_RESERVED_ENUM = 0 } lzma_reserved_enum;
typedef struct {
	const uint8_t *next_in;
	size_t avail_in;
	uint64_t total_in;
	uint8_t *next_out;
	size_t avail_out;
	uint64_t total_out;
	const void *allocator; /* lzma_allocator * */
	void *internal;        /* lzma_internal * */
	void *reserved_ptr1;
	void *reserved_ptr2;
	void *reserved_ptr3;
	void *reserved_ptr4;
	uint64_t seek_pos;
	uint64_t reserved_int2;
	size_t reserved_int3;
	size_t reserved_int4;
	lzma_reserved_enum reserved_enum1;
	lzma_reserved_enum reserved_enum2;
} lzma_stream;

#define LZMA_OK 0
#define LZMA_STREAM_END 1
#define LZMA_RUN 0
#define LZMA_FINISH 3
#define LZMA_CONCATENATED 0x08

#define LZMA_STREAM_INIT                                                       \
	{                                                                          \
		NULL, 0, 0, NULL, 0, 0, NULL, NULL, NULL, NULL, NULL, NULL, 0, 0, 0, 0, \
			LZMA_RESERVED_ENUM, LZMA_RESERVED_ENUM                              \
	}

extern lzma_ret lzma_code(lzma_stream *strm, lzma_action action);
extern lzma_ret lzma_stream_decoder(lzma_stream *strm, uint64_t memlimit,
	uint32_t flags);
extern lzma_ret lzma_alone_decoder(lzma_stream *strm, uint64_t memlimit);

/* ---- 垫片接口 ---- */
#define GRS_MAXBUFSIZ (32 * 1024) /* file.c MAXBUFSIZ */

/*
 * errno 残值镜像（Apple warn 协议复刻，probe-aa5 P9 实测确诊）：Apple
 * 进程 errno 为粘滞残值——库错误路径（lzma_code/gzread 逻辑失败/BZ default
 * 臂）不触碰 errno，多文件场景 warn 打印上一失败 syscall 的残值（实测：
 * 目录 EISDIR 后接垃圾 xz → 第二条诊断 "Is a directory"）。Rust 运行时会
 * 扰动 live errno（实测清零）→ 垫片维护影子残值：仅在垫片内观察到的
 * syscall 失败点（read/lseek/gzread）记录；库错误路径不记录（保持影子 =
 * 最近 syscall 残值，与 Apple live 同源）。进程起始影子 = 0（与 Apple
 * 初值一致——单文件垃圾流实测 "Undefined error: 0" 两侧全等）。
 */
static int grs_errno_shadow;

int
grs_derrno(void)
{
	return (grs_errno_shadow);
}

/* Rust 侧 note：失败 syscall 的 errno 原始码（traverse 目录短路 EISDIR /
 * metadata/open 失败等垫片外 syscall 源——Apple warn 残值链同源）。 */
void
grs_dnote(int code)
{
	grs_errno_shadow = code;
}

#define GRS_NOTE_ERRNO() (grs_errno_shadow = errno)

#define GRS_KIND_GZIP 1
#define GRS_KIND_BZIP 2
#define GRS_KIND_XZ 3
#define GRS_KIND_LZMA 4

typedef struct grs_dcomp {
	int kind;
	int fd; /* 借用：调用方拥有 close */
	int plain; /* bzip2 魔数错回落：本句柄后续恒 plain（file.c L95-96 粘滞） */
	gzFile gz;
	BZFILE *bz;
	lzma_stream lstrm;
	int laction;
	uint8_t lin[GRS_MAXBUFSIZ]; /* xz/lzma 输入缓冲（file.c lin_buf） */
	uint8_t buf[GRS_MAXBUFSIZ]; /* 解压输出缓冲（file.c buffer） */
	uint8_t *bufpos;            /* file.c bufpos（指针语义） */
	size_t bufrem;
} grs_dcomp;

/* grep_open 解压初始化段（file.c L314-345）。NULL = 失败（errno 保留残值：
 * gzdopen/BZ2_bzdopen/decoder-init 实际仅 OOM 可达，诊断走调用点 errno）。 */
grs_dcomp *grs_dopen(int fd, int kind)
{
	grs_dcomp *h = calloc(1, sizeof *h);

	if (h == NULL)
		return (NULL);
	h->kind = kind;
	h->fd = fd;
	switch (kind) {
	case GRS_KIND_GZIP:
		if ((h->gz = gzdopen(fd, "r")) == NULL) {
			free(h);
			return (NULL);
		}
		break;
	case GRS_KIND_BZIP:
		if ((h->bz = BZ2_bzdopen(fd, "r")) == NULL) {
			free(h);
			return (NULL);
		}
		break;
	case GRS_KIND_XZ:
	case GRS_KIND_LZMA: {
		lzma_ret r;

		if (kind == GRS_KIND_XZ)
			r = lzma_stream_decoder(&h->lstrm, UINT64_MAX,
			    LZMA_CONCATENATED);
		else
			r = lzma_alone_decoder(&h->lstrm, UINT64_MAX);
		if (r != LZMA_OK) {
			free(h);
			return (NULL);
		}
		h->lstrm.avail_in = 0;
		h->lstrm.avail_out = GRS_MAXBUFSIZ;
		h->laction = LZMA_RUN;
		break;
	}
	default:
		free(h);
		return (NULL);
	}
	return (h);
}

/* grep_refill 复刻（file.c L80-180）：0 = 成功（bufrem 可为 0 = EOF），
 * -1 = 错误。FILE_MMAP 早退在 Rust 侧（filebehave=Mmap 不进解压路径）。 */
static int
grs_refill(grs_dcomp *h)
{
	ssize_t nr;

	h->bufpos = h->buf;
	h->bufrem = 0;
	switch (h->kind) {
	case GRS_KIND_GZIP:
		nr = gzread(h->gz, (char *)h->buf, GRS_MAXBUFSIZ);
		break;
	case GRS_KIND_BZIP: {
		int bzerr;

		if (h->plain) {
			/* 魔数回落后恒 plain（file.c L95-96） */
			nr = read(h->fd, h->buf, GRS_MAXBUFSIZ);
			break;
		}
		bzerr = BZ_OK;
		nr = BZ2_bzRead(&bzerr, h->bz, (char *)h->buf, GRS_MAXBUFSIZ);
		switch (bzerr) {
		case BZ_OK:
		case BZ_STREAM_END:
			/* No problem, nr will be okay */
			break;
		case BZ_DATA_ERROR_MAGIC:
			/*
			 * 非 bzip2 格式：BZ2_bzRead 中止（对比 gzread 直通）。
			 * 从头重开、此后 plain read（file.c L116-130）。
			 */
			BZ2_bzReadClose(&bzerr, h->bz);
			h->bz = NULL;
			h->plain = 1;
			if (lseek(h->fd, 0, SEEK_SET) == -1) {
				GRS_NOTE_ERRNO();
				return (-1);
			}
			nr = read(h->fd, h->buf, GRS_MAXBUFSIZ);
			break;
		default:
			/* Make sure we exit with an error——库类错误（非魔数回落
			 * I/O）：不记录影子（Apple live = 残值，与影子同源；
			 * 尾部 nr<0 note 不适用于此路） */
			return (-1);
		}
		break;
	}
	case GRS_KIND_XZ:
	case GRS_KIND_LZMA: {
		lzma_ret lzmaret;

		h->lstrm.next_out = h->buf;
		do {
			if (h->lstrm.avail_in == 0) {
				h->lstrm.next_in = h->lin;
				nr = read(h->fd, h->lin, GRS_MAXBUFSIZ);
				if (nr < 0) {
					GRS_NOTE_ERRNO();
					return (-1);
				}
				else if (nr == 0)
					h->laction = LZMA_FINISH;
				h->lstrm.avail_in = (size_t)nr;
			}
			lzmaret = lzma_code(&h->lstrm, h->laction);
			if (lzmaret != LZMA_OK && lzmaret != LZMA_STREAM_END)
				return (-1);
			if (h->lstrm.avail_out == 0 ||
			    lzmaret == LZMA_STREAM_END) {
				h->bufrem = GRS_MAXBUFSIZ - h->lstrm.avail_out;
				h->lstrm.next_out = h->buf;
				h->lstrm.avail_out = GRS_MAXBUFSIZ;
			}
		} while (h->bufrem == 0 && lzmaret != LZMA_STREAM_END);
		return (0);
	}
	default:
		return (-1);
	}
	if (nr < 0) {
		/* syscall/库 I/O 失败点：errno 为内核或 libz 刚置残值 → 记录
		 *（BZ default 臂与 lzma_code 库错误不经此路——影子保持） */
		GRS_NOTE_ERRNO();
		return (-1);
	}
	h->bufrem = (size_t)nr;
	return (0);
}

/* open 时早 refill（file.c L347-349 "also catches errors early"）：
 * 0 = 成功（含空流 STREAM_END bufrem=0），-1 = open 失败。 */
int
grs_drefill(grs_dcomp *h)
{
	return (grs_refill(h));
}

/* 读取适配：内部缓冲优先，空则 refill；0 = EOF，-1 = 错误（errno 残值），
 * >0 = 字节数。调用方缓冲恒非空（RecordReader 固定窗口）。 */
ssize_t
grs_dread(grs_dcomp *h, uint8_t *out, size_t n)
{
	size_t cp;

	if (h->bufrem == 0 && grs_refill(h) != 0)
		return (-1);
	if (h->bufrem == 0)
		return (0);
	cp = h->bufrem < n ? h->bufrem : n;
	memcpy(out, h->bufpos, cp);
	h->bufpos += cp;
	h->bufrem -= cp;
	return ((ssize_t)cp);
}

/* grep_close 对应（file.c L372-389）：仅释放句柄结构；fd 由 Rust File
 * 关闭；库级清理不调用（与 Apple 泄漏一致——见文件头注释）。 */
void
grs_dclose(grs_dcomp *h)
{
	free(h);
}