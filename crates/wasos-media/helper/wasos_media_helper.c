/*
 * Auxiliar nativo aislado para WasOS MED02 (demultiplexado MP4 sin red ni escritura a disco).
 *
 * Lee exclusivamente mediante rangos autorizados por el host sobre stdin/stdout (WM01 v1).
 * Aplica RLIMIT_*, PR_SET_NO_NEW_PRIVS y filtro seccomp-bpf antes de procesar el archivo.
 */
#define _GNU_SOURCE
#include <errno.h>
#include <inttypes.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/avutil.h>
#include <libavutil/error.h>
#include <libavutil/hwcontext.h>
#include <libavutil/log.h>
#include <libavutil/mem.h>
#include <libavutil/opt.h>
#include <libswresample/swresample.h>
#include <libswscale/swscale.h>
#include <jpeglib.h>
#include <setjmp.h>
#include <webp/decode.h>

#if LIBAVUTIL_VERSION_MAJOR >= 58
#define WASOS_FRAME_DURATION(f) ((f)->duration)
#else
#define WASOS_FRAME_DURATION(f) ((f)->pkt_duration)
#endif

#if defined(__linux__)
#include <linux/audit.h>
#include <linux/filter.h>
#include <linux/seccomp.h>
#include <sys/mman.h>
#include <sys/prctl.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#endif

#define HELPER_MAGIC "WM01"
#define HELPER_PROTOCOL_VERSION 1u
#define HELPER_HEADER_BYTES 20u

#define TAG_HELLO 1u
#define TAG_HELLO_OK 2u
#define TAG_RANGE_REQ 3u
#define TAG_RANGE_OK 4u
#define TAG_BYE 5u
#define TAG_BYE_OK 6u
#define TAG_ERR 7u
#define TAG_OPEN_MP4 8u
#define TAG_SOURCE_READ_REQ 9u
#define TAG_SOURCE_READ_RES 10u
#define TAG_TRACKS_OK 11u
#define TAG_OPEN_VIDEO 12u
#define TAG_VIDEO_OPEN_OK 13u
#define TAG_NEXT_VIDEO_FRAME 14u
#define TAG_VIDEO_FRAME_OK 15u
#define TAG_VIDEO_EOF 16u
#define TAG_RELEASE_VIDEO_FRAME 17u
#define TAG_RELEASE_OK 18u
#define TAG_OPEN_AUDIO 19u
#define TAG_AUDIO_OPEN_OK 20u
#define TAG_NEXT_AUDIO_FRAME 21u
#define TAG_AUDIO_FRAME_OK 22u
#define TAG_AUDIO_EOF 23u
#define TAG_RELEASE_AUDIO_FRAME 24u
#define TAG_VIDEO_FRAME_SHM_OK 25u
#define TAG_SEEK 26u
#define TAG_SEEK_OK 27u
#define TAG_DECODE_IMAGE 28u
#define TAG_IMAGE_OK 29u
#define MEDIA_SHM_FD 3
#define SEEK_PAYLOAD_BYTES 8u

#define HELPER_ERR_FORMAT 1u
#define HELPER_ERR_INVALID 2u
#define HELPER_ERR_QUOTA 3u
#define HELPER_ERR_UNSUPPORTED 4u
#define HELPER_ERR_IO 5u
#define HELPER_ERR_DIMENSIONS 6u

#define MAX_TRACKS 8u
#define MAX_CODEC_EXTRA_BYTES (64u * 1024u)
#define MAX_ALLOWED_PAYLOAD (4u * 1024u * 1024u)
#define DEFAULT_MAX_CHUNK (256u * 1024u)
#define AVIO_BUFFER_BYTES (64u * 1024u)
#define MP4_PROBESIZE_BYTES (256 * 1024)
#define MP4_MAX_ANALYZE_US (5 * AV_TIME_BASE)
#define TRACK_ENTRY_BYTES 48u
#define VIDEO_OPEN_REQ_BYTES 24u
#define VIDEO_OPEN_OK_BYTES 24u
#define VIDEO_FRAME_HEADER_BYTES 112u
#define RELEASE_VIDEO_REQ_BYTES 16u
#define AUDIO_OPEN_REQ_BYTES 24u
#define AUDIO_OPEN_OK_BYTES 24u
#define AUDIO_FRAME_HEADER_BYTES 64u
#define RELEASE_AUDIO_REQ_BYTES 16u
#define PIX_FMT_YUV420P 1u
#define AUDIO_SAMPLE_FMT_PCM_F32 2u
#define DURATION_UNKNOWN UINT64_MAX

#define CODEC_H264 1u
#define CODEC_VP9 2u
#define CODEC_AV1 3u
#define CODEC_AAC 4u
#define CODEC_OPUS 5u
#define CODEC_MP3 6u
#define CODEC_HEVC 7u

#define KIND_VIDEO 1u
#define KIND_AUDIO 2u

static void put_u16_le(uint8_t *dst, uint16_t v) {
    dst[0] = (uint8_t)(v & 0xffu);
    dst[1] = (uint8_t)((v >> 8) & 0xffu);
}

static void put_u32_le(uint8_t *dst, uint32_t v) {
    dst[0] = (uint8_t)(v & 0xffu);
    dst[1] = (uint8_t)((v >> 8) & 0xffu);
    dst[2] = (uint8_t)((v >> 16) & 0xffu);
    dst[3] = (uint8_t)((v >> 24) & 0xffu);
}

static void put_u64_le(uint8_t *dst, uint64_t v) {
    for (unsigned i = 0; i < 8; i++) {
        dst[i] = (uint8_t)((v >> (i * 8u)) & 0xffu);
    }
}

static uint16_t get_u16_le(const uint8_t *src) {
    return (uint16_t)src[0] | ((uint16_t)src[1] << 8);
}

static uint32_t get_u32_le(const uint8_t *src) {
    return (uint32_t)src[0]
         | ((uint32_t)src[1] << 8)
         | ((uint32_t)src[2] << 16)
         | ((uint32_t)src[3] << 24);
}

static uint64_t get_u64_le(const uint8_t *src) {
    uint64_t v = 0;
    for (unsigned i = 0; i < 8; i++) {
        v |= ((uint64_t)src[i]) << (i * 8u);
    }
    return v;
}

static int read_exact(int fd, uint8_t *buf, size_t len) {
    size_t off = 0;
    while (off < len) {
        ssize_t n = read(fd, buf + off, len - off);
        if (n < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        if (n == 0) {
            return -1;
        }
        off += (size_t)n;
    }
    return 0;
}

static int write_exact(int fd, const uint8_t *buf, size_t len) {
    size_t off = 0;
    while (off < len) {
        ssize_t n = write(fd, buf + off, len - off);
        if (n < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        if (n == 0) {
            return -1;
        }
        off += (size_t)n;
    }
    return 0;
}

typedef struct {
    uint16_t version;
    uint8_t tag;
    uint64_t correlation;
    uint32_t payload_len;
} Header;

static int send_frame(uint8_t tag, uint64_t corr, const uint8_t *payload, uint32_t len) {
    uint8_t hdr[HELPER_HEADER_BYTES];
    memcpy(hdr, HELPER_MAGIC, 4);
    put_u16_le(hdr + 4, HELPER_PROTOCOL_VERSION);
    hdr[6] = tag;
    hdr[7] = 0;
    put_u64_le(hdr + 8, corr);
    put_u32_le(hdr + 16, len);
    if (write_exact(STDOUT_FILENO, hdr, sizeof(hdr)) != 0) {
        return -1;
    }
    if (len > 0 && write_exact(STDOUT_FILENO, payload, len) != 0) {
        return -1;
    }
    return 0;
}

static int send_err(uint64_t corr, uint32_t code) {
    uint8_t buf[4];
    put_u32_le(buf, code);
    return send_frame(TAG_ERR, corr, buf, sizeof(buf));
}

static int recv_frame(Header *out_hdr, uint8_t **out_payload, uint32_t max_payload) {
    uint8_t hdr[HELPER_HEADER_BYTES];
    if (read_exact(STDIN_FILENO, hdr, sizeof(hdr)) != 0) {
        return -1;
    }
    if (memcmp(hdr, HELPER_MAGIC, 4) != 0) {
        return -1;
    }
    uint16_t ver = get_u16_le(hdr + 4);
    uint8_t tag = hdr[6];
    uint8_t res = hdr[7];
    uint64_t corr = get_u64_le(hdr + 8);
    uint32_t plen = get_u32_le(hdr + 16);
    if (ver != HELPER_PROTOCOL_VERSION || res != 0 || plen > max_payload) {
        return -1;
    }
    uint8_t *payload = NULL;
    if (plen > 0) {
        payload = (uint8_t *)malloc(plen);
        if (!payload) {
            return -1;
        }
        if (read_exact(STDIN_FILENO, payload, plen) != 0) {
            free(payload);
            return -1;
        }
    }
    out_hdr->version = ver;
    out_hdr->tag = tag;
    out_hdr->correlation = corr;
    out_hdr->payload_len = plen;
    *out_payload = payload;
    return 0;
}

#if defined(__linux__)
static int apply_sandbox(void) {
    struct rlimit rl;

    rl.rlim_cur = 0;
    rl.rlim_max = 0;
    if (setrlimit(RLIMIT_CORE, &rl) != 0) return -1;

    rl.rlim_cur = 14400;
    rl.rlim_max = 14400;
    if (setrlimit(RLIMIT_CPU, &rl) != 0) return -1;

    rl.rlim_cur = 1024ULL * 1024ULL * 1024ULL;
    rl.rlim_max = 1024ULL * 1024ULL * 1024ULL;
    if (setrlimit(RLIMIT_AS, &rl) != 0) return -1;

    rl.rlim_cur = 16;
    rl.rlim_max = 16;
    if (setrlimit(RLIMIT_NOFILE, &rl) != 0) return -1;

    rl.rlim_cur = 0;
    rl.rlim_max = 0;
    if (setrlimit(RLIMIT_FSIZE, &rl) != 0) return -1;

    if (prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0) return -1;

#if defined(__x86_64__)
    const uint32_t expected_arch = AUDIT_ARCH_X86_64;
#elif defined(__aarch64__)
    const uint32_t expected_arch = AUDIT_ARCH_AARCH64;
#else
    return -1;
#endif

#define ALLOW_SYSCALL(nr) \
    BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, (nr), 0, 1), \
    BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ALLOW)

    struct sock_filter filter[] = {
        BPF_STMT(BPF_LD | BPF_W | BPF_ABS, (uint32_t)offsetof(struct seccomp_data, arch)),
        BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, expected_arch, 1, 0),
        BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_KILL_PROCESS),
        BPF_STMT(BPF_LD | BPF_W | BPF_ABS, (uint32_t)offsetof(struct seccomp_data, nr)),

        ALLOW_SYSCALL(SYS_read),
        ALLOW_SYSCALL(SYS_write),
        ALLOW_SYSCALL(SYS_close),
        ALLOW_SYSCALL(SYS_fstat),
        ALLOW_SYSCALL(SYS_lseek),
        ALLOW_SYSCALL(SYS_brk),
        ALLOW_SYSCALL(SYS_mmap),
        ALLOW_SYSCALL(SYS_munmap),
        ALLOW_SYSCALL(SYS_mprotect),
        ALLOW_SYSCALL(SYS_mremap),
        ALLOW_SYSCALL(SYS_madvise),
        ALLOW_SYSCALL(SYS_rt_sigreturn),
        ALLOW_SYSCALL(SYS_rt_sigprocmask),
        ALLOW_SYSCALL(SYS_exit),
        ALLOW_SYSCALL(SYS_exit_group),
        ALLOW_SYSCALL(SYS_getrandom),
        ALLOW_SYSCALL(SYS_clock_gettime),
        ALLOW_SYSCALL(SYS_futex),
#ifdef SYS_rseq
        ALLOW_SYSCALL(SYS_rseq),
#endif
#ifdef SYS_getpid
        ALLOW_SYSCALL(SYS_getpid),
#endif
#ifdef SYS_gettid
        ALLOW_SYSCALL(SYS_gettid),
#endif
#ifdef SYS_sched_yield
        ALLOW_SYSCALL(SYS_sched_yield),
#endif
        /* Cualquier syscall no listada (red, apertura de rutas, escritura en disco, exec, fork)
         * queda denegada por el kernel. */
        BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ERRNO | (EPERM & SECCOMP_RET_DATA)),
    };
#undef ALLOW_SYSCALL

    struct sock_fprog prog = {
        .len = (unsigned short)(sizeof(filter) / sizeof(filter[0])),
        .filter = filter,
    };
    if (prctl(PR_SET_SECCOMP, SECCOMP_MODE_FILTER, &prog) != 0) return -1;
    return 0;
}
#else
static int apply_sandbox(void) {
    return -1;
}
#endif

typedef struct {
    uint64_t corr;
    uint64_t source_size;
    uint64_t pos;
    uint32_t max_chunk;
    uint32_t max_payload;
    int io_failed;
} RangeReader;

static int reader_read(void *opaque, uint8_t *buf, int buf_size) {
    RangeReader *r = (RangeReader *)opaque;
    if (!r || buf_size <= 0 || r->io_failed) {
        return AVERROR_EOF;
    }
    if (r->pos >= r->source_size) {
        return AVERROR_EOF;
    }
    uint64_t rem = r->source_size - r->pos;
    uint32_t want = (uint32_t)buf_size;
    if (want > r->max_chunk) want = r->max_chunk;
    if ((uint64_t)want > rem) want = (uint32_t)rem;
    if (want == 0) {
        return AVERROR_EOF;
    }

    uint8_t req[12];
    put_u64_le(req, r->pos);
    put_u32_le(req + 8, want);
    if (send_frame(TAG_SOURCE_READ_REQ, r->corr, req, sizeof(req)) != 0) {
        r->io_failed = 1;
        return AVERROR(EIO);
    }

    Header hdr;
    uint8_t *payload = NULL;
    if (recv_frame(&hdr, &payload, r->max_payload) != 0) {
        r->io_failed = 1;
        return AVERROR(EIO);
    }
    if (hdr.correlation != r->corr || hdr.tag != TAG_SOURCE_READ_RES || hdr.payload_len < 8) {
        free(payload);
        r->io_failed = 1;
        return AVERROR(EIO);
    }
    uint64_t reply_off = get_u64_le(payload);
    uint32_t got = hdr.payload_len - 8u;
    if (reply_off != r->pos || got > want) {
        free(payload);
        r->io_failed = 1;
        return AVERROR(EIO);
    }
    if (got == 0) {
        free(payload);
        return AVERROR_EOF;
    }
    memcpy(buf, payload + 8, got);
    free(payload);
    r->pos += (uint64_t)got;
    return (int)got;
}

static int64_t reader_seek(void *opaque, int64_t offset, int whence) {
    RangeReader *r = (RangeReader *)opaque;
    if (!r || r->io_failed) {
        return AVERROR(EIO);
    }
    if (whence == AVSEEK_SIZE) {
        if (r->source_size > (uint64_t)INT64_MAX) return AVERROR(EINVAL);
        return (int64_t)r->source_size;
    }
    int64_t base = 0;
    int origin = whence & ~AVSEEK_FORCE;
    if (origin == SEEK_SET) {
        base = 0;
    } else if (origin == SEEK_CUR) {
        if (r->pos > (uint64_t)INT64_MAX) return AVERROR(EINVAL);
        base = (int64_t)r->pos;
    } else if (origin == SEEK_END) {
        if (r->source_size > (uint64_t)INT64_MAX) return AVERROR(EINVAL);
        base = (int64_t)r->source_size;
    } else {
        return AVERROR(EINVAL);
    }
    if (offset > 0 && base > INT64_MAX - offset) return AVERROR(EINVAL);
    if (offset < 0 && base < -offset) return AVERROR(EINVAL);
    int64_t target = base + offset;
    if (target < 0 || (uint64_t)target > r->source_size) return AVERROR(EINVAL);
    r->pos = (uint64_t)target;
    return target;
}

static uint32_t map_codec_id(enum AVCodecID id) {
    switch (id) {
        case AV_CODEC_ID_H264: return CODEC_H264;
        case AV_CODEC_ID_HEVC: return CODEC_HEVC;
        case AV_CODEC_ID_VP9: return CODEC_VP9;
        case AV_CODEC_ID_AV1: return CODEC_AV1;
        case AV_CODEC_ID_AAC: return CODEC_AAC;
        case AV_CODEC_ID_OPUS: return CODEC_OPUS;
        case AV_CODEC_ID_MP3: return CODEC_MP3;
        default: return 0;
    }
}

static const AVInputFormat *find_allowed_input_format(RangeReader *r) {
    uint8_t magic[4] = {0, 0, 0, 0};
    uint64_t saved_pos = r->pos;
    r->pos = 0;
    int got = reader_read(r, magic, 4);
    r->pos = saved_pos;
    if (r->io_failed) {
        return NULL;
    }
    if (got >= 4 && magic[0] == 0x1Au && magic[1] == 0x45u && magic[2] == 0xDFu && magic[3] == 0xA3u) {
        return av_find_input_format("matroska,webm");
    }
    if (got >= 3 && magic[0] == 'I' && magic[1] == 'D' && magic[2] == '3') {
        return av_find_input_format("mp3");
    }
    if (got >= 2 && magic[0] == 0xFFu && (magic[1] & 0xE0u) == 0xE0u) {
        return av_find_input_format("mp3");
    }
    return av_find_input_format("mov,mp4,m4a,3gp,3g2,mj2");
}

static uint64_t duration_to_ms(int64_t dur) {
    if (dur <= 0 || dur == AV_NOPTS_VALUE) {
        return DURATION_UNKNOWN;
    }
    __uint128_t ms = ((__uint128_t)(uint64_t)dur * 1000u) / (uint64_t)AV_TIME_BASE;
    if (ms >= DURATION_UNKNOWN) return DURATION_UNKNOWN;
    return (uint64_t)ms;
}

static int handle_open_mp4(uint64_t corr, const uint8_t *payload, uint32_t plen, uint32_t max_payload) {
    if (plen != 12u) {
        return send_err(corr, HELPER_ERR_INVALID);
    }
    uint64_t source_size = get_u64_le(payload);
    uint32_t max_chunk = get_u32_le(payload + 8);
    if (source_size == 0 || max_chunk == 0 || max_chunk > DEFAULT_MAX_CHUNK) {
        return send_err(corr, HELPER_ERR_INVALID);
    }

    RangeReader reader;
    memset(&reader, 0, sizeof(reader));
    reader.corr = corr;
    reader.source_size = source_size;
    reader.max_chunk = max_chunk;
    reader.max_payload = max_payload;

    uint8_t *avio_buf = (uint8_t *)av_malloc(AVIO_BUFFER_BYTES);
    if (!avio_buf) {
        return send_err(corr, HELPER_ERR_QUOTA);
    }
    AVIOContext *avio_ctx = avio_alloc_context(
        avio_buf,
        (int)AVIO_BUFFER_BYTES,
        0,
        &reader,
        reader_read,
        NULL,
        reader_seek
    );
    if (!avio_ctx) {
        av_free(avio_buf);
        return send_err(corr, HELPER_ERR_QUOTA);
    }

    AVFormatContext *fmt_ctx = avformat_alloc_context();
    if (!fmt_ctx) {
        av_free(avio_ctx->buffer);
        avio_context_free(&avio_ctx);
        return send_err(corr, HELPER_ERR_QUOTA);
    }
    fmt_ctx->pb = avio_ctx;
    fmt_ctx->flags |= AVFMT_FLAG_CUSTOM_IO;
    fmt_ctx->probesize = MP4_PROBESIZE_BYTES;
    fmt_ctx->max_analyze_duration = MP4_MAX_ANALYZE_US;

    const AVInputFormat *mp4_fmt = find_allowed_input_format(&reader);
    if (!mp4_fmt) {
        avformat_free_context(fmt_ctx);
        av_free(avio_ctx->buffer);
        avio_context_free(&avio_ctx);
        if (reader.io_failed) return -1;
        return send_err(corr, HELPER_ERR_UNSUPPORTED);
    }

    AVDictionary *opts = NULL;
    av_dict_set(&opts, "protocol_whitelist", "none", 0);
    av_dict_set(&opts, "enable_drefs", "0", 0);

    int rc = avformat_open_input(&fmt_ctx, "", mp4_fmt, &opts);
    av_dict_free(&opts);
    if (rc < 0) {
        av_free(avio_ctx->buffer);
        avio_context_free(&avio_ctx);
        if (reader.io_failed) {
            return -1;
        }
        return send_err(corr, HELPER_ERR_FORMAT);
    }

    rc = avformat_find_stream_info(fmt_ctx, NULL);
    if (rc < 0) {
        avformat_close_input(&fmt_ctx);
        av_free(avio_ctx->buffer);
        avio_context_free(&avio_ctx);
        if (reader.io_failed) {
            return -1;
        }
        return send_err(corr, HELPER_ERR_INVALID);
    }

    uint8_t out[12u + MAX_TRACKS * TRACK_ENTRY_BYTES];
    uint32_t out_count = 0;

    for (unsigned i = 0; i < fmt_ctx->nb_streams; i++) {
        const AVStream *st = fmt_ctx->streams[i];
        const AVCodecParameters *par = st->codecpar;
        if (!par) continue;

        uint32_t kind = 0;
        if (par->codec_type == AVMEDIA_TYPE_VIDEO) {
            kind = KIND_VIDEO;
        } else if (par->codec_type == AVMEDIA_TYPE_AUDIO) {
            kind = KIND_AUDIO;
        } else {
            continue;
        }

        uint32_t codec = map_codec_id(par->codec_id);
        if (codec == 0) {
            continue;
        }
        if (out_count >= MAX_TRACKS) {
            avformat_close_input(&fmt_ctx);
            av_free(avio_ctx->buffer);
            avio_context_free(&avio_ctx);
            return send_err(corr, HELPER_ERR_QUOTA);
        }
        if (par->extradata_size < 0 || (uint32_t)par->extradata_size > MAX_CODEC_EXTRA_BYTES) {
            avformat_close_input(&fmt_ctx);
            av_free(avio_ctx->buffer);
            avio_context_free(&avio_ctx);
            return send_err(corr, HELPER_ERR_INVALID);
        }
        if (st->time_base.num <= 0 || st->time_base.den <= 0) {
            avformat_close_input(&fmt_ctx);
            av_free(avio_ctx->buffer);
            avio_context_free(&avio_ctx);
            return send_err(corr, HELPER_ERR_INVALID);
        }

        uint32_t width = 0, height = 0, sample_rate = 0, channels = 0;
        if (kind == KIND_VIDEO) {
            if (par->width <= 0 || par->height <= 0) {
                avformat_close_input(&fmt_ctx);
                av_free(avio_ctx->buffer);
                avio_context_free(&avio_ctx);
                return send_err(corr, HELPER_ERR_INVALID);
            }
            width = (uint32_t)par->width;
            height = (uint32_t)par->height;
        } else {
            int nb_ch = par->ch_layout.nb_channels;
            if (par->sample_rate <= 0 || nb_ch <= 0 || nb_ch > 2) {
                avformat_close_input(&fmt_ctx);
                av_free(avio_ctx->buffer);
                avio_context_free(&avio_ctx);
                return send_err(corr, HELPER_ERR_INVALID);
            }
            sample_rate = (uint32_t)par->sample_rate;
            channels = (uint32_t)nb_ch;
        }

        uint64_t track_dur = DURATION_UNKNOWN;
        if (st->duration > 0 && st->duration != AV_NOPTS_VALUE) {
            track_dur = (uint64_t)st->duration;
        }

        uint8_t *slot = out + 12u + (out_count * TRACK_ENTRY_BYTES);
        put_u32_le(slot + 0, out_count + 1u);
        put_u32_le(slot + 4, kind);
        put_u32_le(slot + 8, codec);
        put_u32_le(slot + 12, (uint32_t)st->time_base.num);
        put_u32_le(slot + 16, (uint32_t)st->time_base.den);
        put_u32_le(slot + 20, width);
        put_u32_le(slot + 24, height);
        put_u32_le(slot + 28, sample_rate);
        put_u32_le(slot + 32, channels);
        put_u32_le(slot + 36, (uint32_t)par->extradata_size);
        put_u64_le(slot + 40, track_dur);
        out_count++;
    }

    uint64_t duration_ms = duration_to_ms(fmt_ctx->duration);
    avformat_close_input(&fmt_ctx);
    av_free(avio_ctx->buffer);
    avio_context_free(&avio_ctx);

    if (out_count == 0) {
        return send_err(corr, HELPER_ERR_UNSUPPORTED);
    }

    put_u64_le(out + 0, duration_ms);
    put_u32_le(out + 8, out_count);
    return send_frame(TAG_TRACKS_OK, corr, out, 12u + out_count * TRACK_ENTRY_BYTES);
}

typedef struct {
    int open;
    RangeReader reader;
    AVIOContext *avio_ctx;
    AVFormatContext *fmt_ctx;
    AVCodecContext *dec_ctx;
    AVBufferRef *hw_device_ctx;
    enum AVPixelFormat hw_pix_fmt;
    AVPacket *pkt;
    AVFrame *frame;
    AVFrame *sw_frame;
    struct SwsContext *sws_ctx;
    enum AVPixelFormat sws_src_fmt;
    uint8_t *out_buf;
    size_t out_buf_cap;
    uint8_t *shm_ptr;
    size_t shm_len;
    int use_shm;
    int stream_index;
    uint32_t track_id;
    uint32_t width;
    uint32_t height;
    uint32_t tb_num;
    uint32_t tb_den;
    uint32_t frame_bytes;
    uint32_t max_width;
    uint32_t max_height;
    uint32_t max_frame_bytes;
    uint64_t next_lease_id;
    uint64_t generation;
    uint64_t active_lease_id;
    int eof_sent;
    int drain_done;
    uint64_t skip_until_ms;
} VideoSession;

static enum AVPixelFormat select_hw_format(AVCodecContext *ctx, const enum AVPixelFormat *pix_fmts) {
    const VideoSession *vs = (const VideoSession *)ctx->opaque;
    for (const enum AVPixelFormat *p = pix_fmts; p && *p != AV_PIX_FMT_NONE; p++) {
        if (vs && *p == vs->hw_pix_fmt) {
            return *p;
        }
    }
    return pix_fmts ? pix_fmts[0] : AV_PIX_FMT_NONE;
}

static void try_init_hwaccel(VideoSession *vs, const AVCodec *codec) {
    vs->hw_pix_fmt = AV_PIX_FMT_NONE;
    static const enum AVHWDeviceType preferred[] = {
        AV_HWDEVICE_TYPE_VAAPI,
        AV_HWDEVICE_TYPE_CUDA,
        AV_HWDEVICE_TYPE_VULKAN,
    };
    for (size_t d = 0; d < sizeof(preferred) / sizeof(preferred[0]); d++) {
        for (int i = 0;; i++) {
            const AVCodecHWConfig *cfg = avcodec_get_hw_config(codec, i);
            if (!cfg) {
                break;
            }
            if ((cfg->methods & AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX) == 0) {
                continue;
            }
            if (cfg->device_type != preferred[d]) {
                continue;
            }
            AVBufferRef *hw_ctx = NULL;
            if (av_hwdevice_ctx_create(&hw_ctx, cfg->device_type, NULL, NULL, 0) == 0 && hw_ctx) {
                vs->hw_device_ctx = hw_ctx;
                vs->hw_pix_fmt = cfg->pix_fmt;
                vs->dec_ctx->hw_device_ctx = av_buffer_ref(hw_ctx);
                vs->dec_ctx->opaque = vs;
                vs->dec_ctx->get_format = select_hw_format;
                return;
            }
        }
    }
}

static void video_session_close(VideoSession *vs) {
    if (!vs) return;
#if defined(__linux__)
    if (vs->shm_ptr && vs->shm_len > 0) {
        (void)munmap(vs->shm_ptr, vs->shm_len);
    }
#endif
    if (vs->out_buf) {
        free(vs->out_buf);
    }
    if (vs->sw_frame) {
        av_frame_free(&vs->sw_frame);
    }
    if (vs->sws_ctx) {
        sws_freeContext(vs->sws_ctx);
    }
    if (vs->frame) {
        av_frame_free(&vs->frame);
    }
    if (vs->pkt) {
        av_packet_free(&vs->pkt);
    }
    if (vs->dec_ctx) {
        avcodec_free_context(&vs->dec_ctx);
    }
    if (vs->hw_device_ctx) {
        av_buffer_unref(&vs->hw_device_ctx);
    }
    if (vs->fmt_ctx) {
        avformat_close_input(&vs->fmt_ctx);
    }
    if (vs->avio_ctx) {
        av_free(vs->avio_ctx->buffer);
        avio_context_free(&vs->avio_ctx);
    }
    memset(vs, 0, sizeof(*vs));
    vs->hw_pix_fmt = AV_PIX_FMT_NONE;
    vs->sws_src_fmt = AV_PIX_FMT_NONE;
}

static int yuv420p_frame_bytes(uint32_t w, uint32_t h, uint32_t *out_bytes) {
    if (w == 0 || h == 0 || (w & 1u) != 0 || (h & 1u) != 0) {
        return -1;
    }
    uint64_t pixels = (uint64_t)w * (uint64_t)h;
    uint64_t uv = pixels / 2u;
    uint64_t total = pixels + uv;
    if (total == 0 || total > UINT32_MAX) {
        return -1;
    }
    *out_bytes = (uint32_t)total;
    return 0;
}

static uint64_t ticks_to_ms(int64_t ticks, uint32_t num, uint32_t den) {
    if (ticks <= 0 || num == 0 || den == 0) {
        return 0;
    }
    __uint128_t scaled = ((__uint128_t)(uint64_t)ticks * (__uint128_t)num) * 1000u;
    __uint128_t ms = scaled / (__uint128_t)den;
    if (ms > UINT64_MAX) return UINT64_MAX;
    return (uint64_t)ms;
}

static int handle_open_video(
    VideoSession *vs,
    uint64_t corr,
    const uint8_t *payload,
    uint32_t plen,
    uint32_t max_payload
) {
    if (plen != VIDEO_OPEN_REQ_BYTES) {
        return send_err(corr, HELPER_ERR_INVALID);
    }
    uint64_t source_size = get_u64_le(payload + 0);
    uint32_t max_chunk = get_u32_le(payload + 8);
    uint32_t max_width = get_u32_le(payload + 12);
    uint32_t max_height = get_u32_le(payload + 16);
    uint32_t max_frame_bytes = get_u32_le(payload + 20);
    if (source_size == 0 || max_chunk == 0 || max_chunk > DEFAULT_MAX_CHUNK
        || max_width == 0 || max_height == 0 || max_frame_bytes == 0
        || max_payload <= VIDEO_FRAME_HEADER_BYTES) {
        return send_err(corr, HELPER_ERR_INVALID);
    }

    video_session_close(vs);
    vs->reader.corr = corr;
    vs->reader.source_size = source_size;
    vs->reader.max_chunk = max_chunk;
    vs->reader.max_payload = max_payload;
    vs->max_width = max_width;
    vs->max_height = max_height;
    vs->max_frame_bytes = max_frame_bytes;

    uint8_t *avio_buf = (uint8_t *)av_malloc(AVIO_BUFFER_BYTES);
    if (!avio_buf) {
        return send_err(corr, HELPER_ERR_QUOTA);
    }
    vs->avio_ctx = avio_alloc_context(
        avio_buf,
        (int)AVIO_BUFFER_BYTES,
        0,
        &vs->reader,
        reader_read,
        NULL,
        reader_seek
    );
    if (!vs->avio_ctx) {
        av_free(avio_buf);
        return send_err(corr, HELPER_ERR_QUOTA);
    }

    vs->fmt_ctx = avformat_alloc_context();
    if (!vs->fmt_ctx) {
        video_session_close(vs);
        return send_err(corr, HELPER_ERR_QUOTA);
    }
    vs->fmt_ctx->pb = vs->avio_ctx;
    vs->fmt_ctx->flags |= AVFMT_FLAG_CUSTOM_IO;
    vs->fmt_ctx->probesize = MP4_PROBESIZE_BYTES;
    vs->fmt_ctx->max_analyze_duration = MP4_MAX_ANALYZE_US;

    const AVInputFormat *mp4_fmt = find_allowed_input_format(&vs->reader);
    if (!mp4_fmt) {
        int failed = vs->reader.io_failed;
        video_session_close(vs);
        if (failed) return -1;
        return send_err(corr, HELPER_ERR_UNSUPPORTED);
    }

    AVDictionary *opts = NULL;
    av_dict_set(&opts, "protocol_whitelist", "none", 0);
    av_dict_set(&opts, "enable_drefs", "0", 0);
    int rc = avformat_open_input(&vs->fmt_ctx, "", mp4_fmt, &opts);
    av_dict_free(&opts);
    if (rc < 0) {
        int failed = vs->reader.io_failed;
        video_session_close(vs);
        if (failed) return -1;
        return send_err(corr, HELPER_ERR_FORMAT);
    }

    rc = avformat_find_stream_info(vs->fmt_ctx, NULL);
    if (rc < 0) {
        int failed = vs->reader.io_failed;
        video_session_close(vs);
        if (failed) return -1;
        return send_err(corr, HELPER_ERR_INVALID);
    }

    int v_index = -1;
    for (unsigned i = 0; i < vs->fmt_ctx->nb_streams; i++) {
        const AVStream *st = vs->fmt_ctx->streams[i];
        if (st->codecpar && st->codecpar->codec_type == AVMEDIA_TYPE_VIDEO
            && (st->codecpar->codec_id == AV_CODEC_ID_H264
                || st->codecpar->codec_id == AV_CODEC_ID_HEVC
                || st->codecpar->codec_id == AV_CODEC_ID_VP9
                || st->codecpar->codec_id == AV_CODEC_ID_AV1)) {
            v_index = (int)i;
            break;
        }
    }
    if (v_index < 0) {
        video_session_close(vs);
        return send_err(corr, HELPER_ERR_UNSUPPORTED);
    }

    const AVStream *st = vs->fmt_ctx->streams[v_index];
    const AVCodecParameters *par = st->codecpar;
    if (st->time_base.num <= 0 || st->time_base.den <= 0) {
        video_session_close(vs);
        return send_err(corr, HELPER_ERR_INVALID);
    }
    if (par->width <= 0 || par->height <= 0
        || (uint32_t)par->width > max_width
        || (uint32_t)par->height > max_height) {
        video_session_close(vs);
        return send_err(corr, HELPER_ERR_DIMENSIONS);
    }
    uint32_t w = (uint32_t)par->width;
    uint32_t h = (uint32_t)par->height;
    uint32_t fbytes = 0;
    if (yuv420p_frame_bytes(w, h, &fbytes) != 0) {
        video_session_close(vs);
        return send_err(corr, HELPER_ERR_DIMENSIONS);
    }
    if (fbytes > max_frame_bytes) {
        video_session_close(vs);
        return send_err(corr, HELPER_ERR_QUOTA);
    }

    int use_shm = 0;
#if defined(__linux__)
    struct stat shm_st;
    if (fstat(MEDIA_SHM_FD, &shm_st) == 0 && shm_st.st_size >= (off_t)fbytes) {
        void *mapped = mmap(NULL, (size_t)fbytes, PROT_READ | PROT_WRITE, MAP_SHARED, MEDIA_SHM_FD, 0);
        if (mapped != MAP_FAILED) {
            vs->shm_ptr = (uint8_t *)mapped;
            vs->shm_len = (size_t)fbytes;
            use_shm = 1;
        }
    }
#endif
    vs->use_shm = use_shm;
    if (!vs->use_shm
        && (uint64_t)VIDEO_FRAME_HEADER_BYTES + (uint64_t)fbytes > (uint64_t)max_payload) {
        video_session_close(vs);
        return send_err(corr, HELPER_ERR_QUOTA);
    }

    const AVCodec *codec = avcodec_find_decoder(par->codec_id);
    if (!codec) {
        video_session_close(vs);
        return send_err(corr, HELPER_ERR_UNSUPPORTED);
    }
    vs->dec_ctx = avcodec_alloc_context3(codec);
    if (!vs->dec_ctx) {
        video_session_close(vs);
        return send_err(corr, HELPER_ERR_QUOTA);
    }
    if (avcodec_parameters_to_context(vs->dec_ctx, par) < 0) {
        video_session_close(vs);
        return send_err(corr, HELPER_ERR_INVALID);
    }
    /* Decodificación de un solo hilo para respetar seccomp-bpf (sin clone). */
    vs->dec_ctx->thread_count = 1;
    vs->dec_ctx->thread_type = 0;
    try_init_hwaccel(vs, codec);

    if (avcodec_open2(vs->dec_ctx, codec, NULL) < 0) {
        video_session_close(vs);
        return send_err(corr, HELPER_ERR_INVALID);
    }

    vs->pkt = av_packet_alloc();
    vs->frame = av_frame_alloc();
    vs->sw_frame = av_frame_alloc();
    vs->out_buf_cap = vs->use_shm
        ? (size_t)VIDEO_FRAME_HEADER_BYTES
        : ((size_t)VIDEO_FRAME_HEADER_BYTES + (size_t)fbytes);
    vs->out_buf = (uint8_t *)malloc(vs->out_buf_cap);
    if (!vs->pkt || !vs->frame || !vs->sw_frame || !vs->out_buf) {
        video_session_close(vs);
        return send_err(corr, HELPER_ERR_QUOTA);
    }

    vs->stream_index = v_index;
    vs->track_id = (uint32_t)(v_index + 1);
    vs->width = w;
    vs->height = h;
    vs->tb_num = (uint32_t)st->time_base.num;
    vs->tb_den = (uint32_t)st->time_base.den;
    vs->frame_bytes = fbytes;
    vs->next_lease_id = 1u;
    vs->generation = 1u;
    vs->active_lease_id = 0u;
    vs->eof_sent = 0;
    vs->drain_done = 0;
    vs->skip_until_ms = 0u;
    vs->open = 1;

    uint8_t reply[VIDEO_OPEN_OK_BYTES];
    put_u32_le(reply + 0, vs->track_id);
    put_u32_le(reply + 4, vs->width);
    put_u32_le(reply + 8, vs->height);
    put_u32_le(reply + 12, vs->tb_num);
    put_u32_le(reply + 16, vs->tb_den);
    put_u32_le(reply + 20, vs->frame_bytes);
    return send_frame(TAG_VIDEO_OPEN_OK, corr, reply, sizeof(reply));
}

static int handle_next_video_frame(VideoSession *vs, uint64_t corr, uint32_t plen) {
    if (!vs->open || plen != 0u) {
        return send_err(corr, HELPER_ERR_INVALID);
    }
    if (vs->active_lease_id != 0u) {
        return send_err(corr, HELPER_ERR_QUOTA);
    }
    if (vs->drain_done) {
        return send_frame(TAG_VIDEO_EOF, corr, NULL, 0);
    }

    vs->reader.corr = corr;

    for (;;) {
        int rc = avcodec_receive_frame(vs->dec_ctx, vs->frame);
        if (rc == 0) {
            AVFrame *raw = vs->frame;
            if (vs->skip_until_ms > 0u) {
                int64_t raw_pts = (raw->best_effort_timestamp != AV_NOPTS_VALUE)
                    ? raw->best_effort_timestamp
                    : raw->pts;
                uint64_t raw_pts_ms = (raw_pts != AV_NOPTS_VALUE)
                    ? ticks_to_ms(raw_pts, vs->tb_num, vs->tb_den)
                    : 0u;
                if (raw_pts_ms < vs->skip_until_ms) {
                    av_frame_unref(raw);
                    continue;
                }
                vs->skip_until_ms = 0u;
            }
            AVFrame *f = raw;
            if (vs->hw_pix_fmt != AV_PIX_FMT_NONE && raw->format == vs->hw_pix_fmt) {
                av_frame_unref(vs->sw_frame);
                if (av_hwframe_transfer_data(vs->sw_frame, raw, 0) < 0) {
                    av_frame_unref(raw);
                    return send_err(corr, HELPER_ERR_IO);
                }
                vs->sw_frame->pts = raw->pts;
                vs->sw_frame->best_effort_timestamp = raw->best_effort_timestamp;
                WASOS_FRAME_DURATION(vs->sw_frame) = WASOS_FRAME_DURATION(raw);
                f = vs->sw_frame;
            }
            if (f->width <= 0 || f->height <= 0
                || (uint32_t)f->width != vs->width
                || (uint32_t)f->height != vs->height
                || (uint32_t)f->width > vs->max_width
                || (uint32_t)f->height > vs->max_height) {
                av_frame_unref(raw);
                if (f == vs->sw_frame) av_frame_unref(vs->sw_frame);
                return send_err(corr, HELPER_ERR_DIMENSIONS);
            }
            uint32_t w = vs->width;
            uint32_t h = vs->height;
            uint32_t cw = w / 2u;
            uint32_t ch = h / 2u;
            uint32_t y_off = 0u;
            uint32_t y_span = w * h;
            uint32_t u_off = y_span;
            uint32_t u_span = cw * ch;
            uint32_t v_off = u_off + u_span;
            uint8_t *dst = vs->use_shm
                ? vs->shm_ptr
                : (vs->out_buf + VIDEO_FRAME_HEADER_BYTES);

            if (f->format == AV_PIX_FMT_NV12) {
                if (!f->data[0] || !f->data[1]
                    || f->linesize[0] < (int)w
                    || f->linesize[1] < (int)w) {
                    av_frame_unref(raw);
                    if (f == vs->sw_frame) av_frame_unref(vs->sw_frame);
                    return send_err(corr, HELPER_ERR_INVALID);
                }
                for (uint32_t r = 0; r < h; r++) {
                    memcpy(dst + y_off + (size_t)r * w, f->data[0] + (size_t)r * (size_t)f->linesize[0], w);
                }
                for (uint32_t r = 0; r < ch; r++) {
                    const uint8_t *uv_row = f->data[1] + (size_t)r * (size_t)f->linesize[1];
                    uint8_t *u_row = dst + u_off + (size_t)r * cw;
                    uint8_t *v_row = dst + v_off + (size_t)r * cw;
                    for (uint32_t c = 0; c < cw; c++) {
                        u_row[c] = uv_row[c * 2u];
                        v_row[c] = uv_row[c * 2u + 1u];
                    }
                }
            } else if (f->format == AV_PIX_FMT_YUV420P || f->format == AV_PIX_FMT_YUVJ420P) {
                if (!f->data[0] || !f->data[1] || !f->data[2]
                    || f->linesize[0] < (int)w
                    || f->linesize[1] < (int)cw
                    || f->linesize[2] < (int)cw) {
                    av_frame_unref(raw);
                    if (f == vs->sw_frame) av_frame_unref(vs->sw_frame);
                    return send_err(corr, HELPER_ERR_INVALID);
                }
                for (uint32_t r = 0; r < h; r++) {
                    memcpy(dst + y_off + (size_t)r * w, f->data[0] + (size_t)r * (size_t)f->linesize[0], w);
                }
                for (uint32_t r = 0; r < ch; r++) {
                    memcpy(dst + u_off + (size_t)r * cw, f->data[1] + (size_t)r * (size_t)f->linesize[1], cw);
                }
                for (uint32_t r = 0; r < ch; r++) {
                    memcpy(dst + v_off + (size_t)r * cw, f->data[2] + (size_t)r * (size_t)f->linesize[2], cw);
                }
            } else {
                enum AVPixelFormat src_fmt = (enum AVPixelFormat)f->format;
                if (!vs->sws_ctx || vs->sws_src_fmt != src_fmt) {
                    vs->sws_ctx = sws_getCachedContext(
                        vs->sws_ctx,
                        (int)w, (int)h, src_fmt,
                        (int)w, (int)h, AV_PIX_FMT_YUV420P,
                        SWS_BILINEAR, NULL, NULL, NULL
                    );
                    vs->sws_src_fmt = src_fmt;
                }
                if (!vs->sws_ctx) {
                    av_frame_unref(raw);
                    if (f == vs->sw_frame) av_frame_unref(vs->sw_frame);
                    return send_err(corr, HELPER_ERR_UNSUPPORTED);
                }
                uint8_t *dst_planes[4] = {
                    dst + y_off,
                    dst + u_off,
                    dst + v_off,
                    NULL,
                };
                int dst_stride[4] = { (int)w, (int)cw, (int)cw, 0 };
                int scaled = sws_scale(
                    vs->sws_ctx,
                    (const uint8_t *const *)f->data, f->linesize,
                    0, (int)h,
                    dst_planes, dst_stride
                );
                if (scaled <= 0) {
                    av_frame_unref(raw);
                    if (f == vs->sw_frame) av_frame_unref(vs->sw_frame);
                    return send_err(corr, HELPER_ERR_IO);
                }
            }

            int64_t pts = f->best_effort_timestamp;
            if (pts == AV_NOPTS_VALUE) {
                pts = f->pts;
            }
            if (pts == AV_NOPTS_VALUE) {
                pts = 0;
            }
            uint64_t pts_ms = ticks_to_ms(pts, vs->tb_num, vs->tb_den);
            int64_t frame_dur = WASOS_FRAME_DURATION(f);
            uint64_t dur_ticks = (frame_dur > 0) ? (uint64_t)frame_dur : 0u;
            if (f == vs->sw_frame) {
                av_frame_unref(vs->sw_frame);
            }
            av_frame_unref(raw);

            uint64_t lease_id = vs->next_lease_id++;
            if (vs->next_lease_id == 0u) vs->next_lease_id = 1u;
            vs->active_lease_id = lease_id;

            uint8_t *hdr = vs->out_buf;
            put_u64_le(hdr + 0, lease_id);
            put_u64_le(hdr + 8, vs->generation);
            put_u32_le(hdr + 16, vs->track_id);
            put_u32_le(hdr + 20, w);
            put_u32_le(hdr + 24, h);
            put_u32_le(hdr + 28, PIX_FMT_YUV420P);
            put_u64_le(hdr + 32, (uint64_t)pts);
            put_u64_le(hdr + 40, pts_ms);
            put_u64_le(hdr + 48, dur_ticks);
            put_u32_le(hdr + 56, vs->frame_bytes);
            put_u32_le(hdr + 60, 3u);
            /* Plano Y */
            put_u32_le(hdr + 64, y_off);
            put_u32_le(hdr + 68, w);
            put_u32_le(hdr + 72, w);
            put_u32_le(hdr + 76, h);
            /* Plano U */
            put_u32_le(hdr + 80, u_off);
            put_u32_le(hdr + 84, cw);
            put_u32_le(hdr + 88, cw);
            put_u32_le(hdr + 92, ch);
            /* Plano V */
            put_u32_le(hdr + 96, v_off);
            put_u32_le(hdr + 100, cw);
            put_u32_le(hdr + 104, cw);
            put_u32_le(hdr + 108, ch);

            if (vs->use_shm) {
                return send_frame(TAG_VIDEO_FRAME_SHM_OK, corr, vs->out_buf, VIDEO_FRAME_HEADER_BYTES);
            }
            return send_frame(TAG_VIDEO_FRAME_OK, corr, vs->out_buf, (uint32_t)vs->out_buf_cap);
        }
        if (rc == AVERROR_EOF) {
            vs->drain_done = 1;
            return send_frame(TAG_VIDEO_EOF, corr, NULL, 0);
        }
        if (rc != AVERROR(EAGAIN)) {
            return send_err(corr, HELPER_ERR_INVALID);
        }
        if (vs->eof_sent) {
            vs->drain_done = 1;
            return send_frame(TAG_VIDEO_EOF, corr, NULL, 0);
        }

        int pushed = 0;
        while (!pushed) {
            int pr = av_read_frame(vs->fmt_ctx, vs->pkt);
            if (pr == AVERROR_EOF) {
                vs->eof_sent = 1;
                int sr = avcodec_send_packet(vs->dec_ctx, NULL);
                if (sr < 0 && sr != AVERROR_EOF) {
                    return send_err(corr, HELPER_ERR_INVALID);
                }
                pushed = 1;
                break;
            }
            if (pr < 0) {
                if (vs->reader.io_failed) {
                    return -1;
                }
                return send_err(corr, HELPER_ERR_INVALID);
            }
            if (vs->pkt->stream_index != vs->stream_index) {
                av_packet_unref(vs->pkt);
                continue;
            }
            int sr = avcodec_send_packet(vs->dec_ctx, vs->pkt);
            av_packet_unref(vs->pkt);
            if (sr < 0 && sr != AVERROR(EAGAIN)) {
                return send_err(corr, HELPER_ERR_INVALID);
            }
            pushed = 1;
        }
    }
}

static int handle_release_video_frame(
    VideoSession *vs,
    uint64_t corr,
    const uint8_t *payload,
    uint32_t plen
) {
    if (!vs->open || plen != RELEASE_VIDEO_REQ_BYTES) {
        return send_err(corr, HELPER_ERR_INVALID);
    }
    uint64_t lease_id = get_u64_le(payload + 0);
    uint64_t gen = get_u64_le(payload + 8);
    if (vs->active_lease_id == 0u || lease_id != vs->active_lease_id || gen != vs->generation) {
        return send_err(corr, HELPER_ERR_INVALID);
    }
    vs->active_lease_id = 0u;
    return send_frame(TAG_RELEASE_OK, corr, NULL, 0);
}

typedef struct {
    int open;
    RangeReader reader;
    AVIOContext *avio_ctx;
    AVFormatContext *fmt_ctx;
    AVCodecContext *dec_ctx;
    SwrContext *swr;
    AVPacket *pkt;
    AVFrame *frame;
    uint8_t *out_buf;
    size_t out_buf_cap;
    int stream_index;
    uint32_t track_id;
    uint32_t target_rate;
    uint32_t target_channels;
    uint32_t bytes_per_frame;
    uint32_t max_chunk_bytes;
    uint32_t max_out_frames;
    uint64_t next_lease_id;
    uint64_t generation;
    uint64_t active_lease_id;
    uint64_t emitted_frames;
    int eof_sent;
    int dec_eof;
    int swr_has_extra;
    int drain_done;
    int sync_pts_on_next_frame;
    uint64_t seek_target_ms;
    uint64_t skip_until_ms;
} AudioSession;

static void audio_session_close(AudioSession *as) {
    if (!as) return;
    if (as->out_buf) {
        free(as->out_buf);
    }
    if (as->frame) {
        av_frame_free(&as->frame);
    }
    if (as->pkt) {
        av_packet_free(&as->pkt);
    }
    if (as->swr) {
        swr_free(&as->swr);
    }
    if (as->dec_ctx) {
        avcodec_free_context(&as->dec_ctx);
    }
    if (as->fmt_ctx) {
        avformat_close_input(&as->fmt_ctx);
    }
    if (as->avio_ctx) {
        av_free(as->avio_ctx->buffer);
        avio_context_free(&as->avio_ctx);
    }
    memset(as, 0, sizeof(*as));
}

static int handle_open_audio(
    AudioSession *as,
    uint64_t corr,
    const uint8_t *payload,
    uint32_t plen,
    uint32_t max_payload
) {
    if (plen != AUDIO_OPEN_REQ_BYTES) {
        return send_err(corr, HELPER_ERR_INVALID);
    }
    uint64_t source_size = get_u64_le(payload + 0);
    uint32_t max_chunk = get_u32_le(payload + 8);
    uint32_t target_rate = get_u32_le(payload + 12);
    uint32_t target_channels = get_u32_le(payload + 16);
    uint32_t max_audio_bytes = get_u32_le(payload + 20);
    if (source_size == 0 || max_chunk == 0 || max_chunk > DEFAULT_MAX_CHUNK
        || target_rate < 8000u || target_rate > 96000u
        || target_channels == 0u || target_channels > 2u
        || max_payload <= AUDIO_FRAME_HEADER_BYTES) {
        return send_err(corr, HELPER_ERR_INVALID);
    }
    uint32_t bpf = target_channels * 4u;
    uint32_t max_out_frames = max_audio_bytes / bpf;
    if (max_out_frames == 0u) {
        return send_err(corr, HELPER_ERR_INVALID);
    }
    uint32_t chunk_bytes = max_out_frames * bpf;
    if ((uint64_t)AUDIO_FRAME_HEADER_BYTES + (uint64_t)chunk_bytes > (uint64_t)max_payload) {
        return send_err(corr, HELPER_ERR_QUOTA);
    }

    audio_session_close(as);
    as->reader.corr = corr;
    as->reader.source_size = source_size;
    as->reader.max_chunk = max_chunk;
    as->reader.max_payload = max_payload;

    uint8_t *avio_buf = (uint8_t *)av_malloc(AVIO_BUFFER_BYTES);
    if (!avio_buf) {
        return send_err(corr, HELPER_ERR_QUOTA);
    }
    as->avio_ctx = avio_alloc_context(
        avio_buf,
        (int)AVIO_BUFFER_BYTES,
        0,
        &as->reader,
        reader_read,
        NULL,
        reader_seek
    );
    if (!as->avio_ctx) {
        av_free(avio_buf);
        return send_err(corr, HELPER_ERR_QUOTA);
    }

    as->fmt_ctx = avformat_alloc_context();
    if (!as->fmt_ctx) {
        audio_session_close(as);
        return send_err(corr, HELPER_ERR_QUOTA);
    }
    as->fmt_ctx->pb = as->avio_ctx;
    as->fmt_ctx->flags |= AVFMT_FLAG_CUSTOM_IO;
    as->fmt_ctx->probesize = MP4_PROBESIZE_BYTES;
    as->fmt_ctx->max_analyze_duration = MP4_MAX_ANALYZE_US;

    const AVInputFormat *mp4_fmt = find_allowed_input_format(&as->reader);
    if (!mp4_fmt) {
        int failed = as->reader.io_failed;
        audio_session_close(as);
        if (failed) return -1;
        return send_err(corr, HELPER_ERR_UNSUPPORTED);
    }

    AVDictionary *opts = NULL;
    av_dict_set(&opts, "protocol_whitelist", "none", 0);
    av_dict_set(&opts, "enable_drefs", "0", 0);
    int rc = avformat_open_input(&as->fmt_ctx, "", mp4_fmt, &opts);
    av_dict_free(&opts);
    if (rc < 0) {
        int failed = as->reader.io_failed;
        audio_session_close(as);
        if (failed) return -1;
        return send_err(corr, HELPER_ERR_FORMAT);
    }

    rc = avformat_find_stream_info(as->fmt_ctx, NULL);
    if (rc < 0) {
        int failed = as->reader.io_failed;
        audio_session_close(as);
        if (failed) return -1;
        return send_err(corr, HELPER_ERR_INVALID);
    }

    int a_index = -1;
    for (unsigned i = 0; i < as->fmt_ctx->nb_streams; i++) {
        const AVStream *st = as->fmt_ctx->streams[i];
        if (st->codecpar && st->codecpar->codec_type == AVMEDIA_TYPE_AUDIO
            && (st->codecpar->codec_id == AV_CODEC_ID_AAC
                || st->codecpar->codec_id == AV_CODEC_ID_OPUS
                || st->codecpar->codec_id == AV_CODEC_ID_MP3)) {
            a_index = (int)i;
            break;
        }
    }
    if (a_index < 0) {
        audio_session_close(as);
        return send_err(corr, HELPER_ERR_UNSUPPORTED);
    }

    const AVStream *st = as->fmt_ctx->streams[a_index];
    const AVCodecParameters *par = st->codecpar;
    if (st->time_base.num <= 0 || st->time_base.den <= 0) {
        audio_session_close(as);
        return send_err(corr, HELPER_ERR_INVALID);
    }
    if (par->sample_rate < 8000 || par->sample_rate > 96000
        || par->ch_layout.nb_channels <= 0 || par->ch_layout.nb_channels > 2) {
        audio_session_close(as);
        return send_err(corr, HELPER_ERR_INVALID);
    }

    const AVCodec *codec = avcodec_find_decoder(par->codec_id);
    if (!codec) {
        audio_session_close(as);
        return send_err(corr, HELPER_ERR_UNSUPPORTED);
    }
    as->dec_ctx = avcodec_alloc_context3(codec);
    if (!as->dec_ctx) {
        audio_session_close(as);
        return send_err(corr, HELPER_ERR_QUOTA);
    }
    if (avcodec_parameters_to_context(as->dec_ctx, par) < 0) {
        audio_session_close(as);
        return send_err(corr, HELPER_ERR_INVALID);
    }
    as->dec_ctx->thread_count = 1;
    as->dec_ctx->thread_type = 0;

    if (avcodec_open2(as->dec_ctx, codec, NULL) < 0) {
        audio_session_close(as);
        return send_err(corr, HELPER_ERR_INVALID);
    }

    AVChannelLayout in_layout = {0};
    AVChannelLayout out_layout = {0};
    if (as->dec_ctx->ch_layout.order != AV_CHANNEL_ORDER_UNSPEC
        && as->dec_ctx->ch_layout.nb_channels > 0) {
        if (av_channel_layout_copy(&in_layout, &as->dec_ctx->ch_layout) < 0) {
            audio_session_close(as);
            return send_err(corr, HELPER_ERR_QUOTA);
        }
    } else {
        av_channel_layout_default(&in_layout, par->ch_layout.nb_channels);
    }
    av_channel_layout_default(&out_layout, (int)target_channels);

    rc = swr_alloc_set_opts2(
        &as->swr,
        &out_layout,
        AV_SAMPLE_FMT_FLT,
        (int)target_rate,
        &in_layout,
        as->dec_ctx->sample_fmt,
        as->dec_ctx->sample_rate,
        0,
        NULL
    );
    av_channel_layout_uninit(&in_layout);
    av_channel_layout_uninit(&out_layout);
    if (rc < 0 || !as->swr || swr_init(as->swr) < 0) {
        audio_session_close(as);
        return send_err(corr, HELPER_ERR_INVALID);
    }

    as->pkt = av_packet_alloc();
    as->frame = av_frame_alloc();
    as->out_buf_cap = (size_t)AUDIO_FRAME_HEADER_BYTES + (size_t)chunk_bytes;
    as->out_buf = (uint8_t *)malloc(as->out_buf_cap);
    if (!as->pkt || !as->frame || !as->out_buf) {
        audio_session_close(as);
        return send_err(corr, HELPER_ERR_QUOTA);
    }

    as->stream_index = a_index;
    as->track_id = (uint32_t)(a_index + 1);
    as->target_rate = target_rate;
    as->target_channels = target_channels;
    as->bytes_per_frame = bpf;
    as->max_chunk_bytes = chunk_bytes;
    as->max_out_frames = max_out_frames;
    as->next_lease_id = 1u;
    as->generation = 1u;
    as->active_lease_id = 0u;
    as->emitted_frames = 0u;
    as->eof_sent = 0;
    as->dec_eof = 0;
    as->swr_has_extra = 0;
    as->drain_done = 0;
    as->skip_until_ms = 0u;
    as->open = 1;

    uint8_t reply[AUDIO_OPEN_OK_BYTES];
    put_u32_le(reply + 0, as->track_id);
    put_u32_le(reply + 4, as->target_rate);
    put_u32_le(reply + 8, as->target_channels);
    put_u32_le(reply + 12, 1u);
    put_u32_le(reply + 16, as->target_rate);
    put_u32_le(reply + 20, as->max_chunk_bytes);
    return send_frame(TAG_AUDIO_OPEN_OK, corr, reply, sizeof(reply));
}

static int send_audio_chunk(AudioSession *as, uint64_t corr, uint32_t got_frames) {
    uint32_t byte_len = got_frames * as->bytes_per_frame;
    uint64_t lease_id = as->next_lease_id++;
    if (as->next_lease_id == 0u) as->next_lease_id = 1u;
    as->active_lease_id = lease_id;

    uint64_t pts_frames = as->emitted_frames;
    uint64_t pts_ms = ticks_to_ms((int64_t)pts_frames, 1u, as->target_rate);
    as->emitted_frames += (uint64_t)got_frames;

    uint8_t *hdr = as->out_buf;
    put_u64_le(hdr + 0, lease_id);
    put_u64_le(hdr + 8, as->generation);
    put_u32_le(hdr + 16, as->track_id);
    put_u32_le(hdr + 20, as->target_rate);
    put_u32_le(hdr + 24, as->target_channels);
    put_u32_le(hdr + 28, AUDIO_SAMPLE_FMT_PCM_F32);
    put_u32_le(hdr + 32, got_frames);
    put_u32_le(hdr + 36, byte_len);
    put_u64_le(hdr + 40, pts_frames);
    put_u64_le(hdr + 48, pts_ms);
    put_u64_le(hdr + 56, (uint64_t)got_frames);

    return send_frame(TAG_AUDIO_FRAME_OK, corr, as->out_buf, AUDIO_FRAME_HEADER_BYTES + byte_len);
}

static int handle_next_audio_frame(AudioSession *as, uint64_t corr, uint32_t plen) {
    if (!as->open || plen != 0u) {
        return send_err(corr, HELPER_ERR_INVALID);
    }
    if (as->active_lease_id != 0u) {
        return send_err(corr, HELPER_ERR_QUOTA);
    }
    if (as->drain_done) {
        return send_frame(TAG_AUDIO_EOF, corr, NULL, 0);
    }

    as->reader.corr = corr;
    uint8_t *dst = as->out_buf + AUDIO_FRAME_HEADER_BYTES;

    for (;;) {
        if (as->swr_has_extra || as->dec_eof) {
            int got = swr_convert(as->swr, &dst, (int)as->max_out_frames, NULL, 0);
            if (got < 0) {
                return send_err(corr, HELPER_ERR_INVALID);
            }
            if (got > 0) {
                as->swr_has_extra = ((uint32_t)got == as->max_out_frames);
                return send_audio_chunk(as, corr, (uint32_t)got);
            }
            as->swr_has_extra = 0;
            if (as->dec_eof) {
                as->drain_done = 1;
                return send_frame(TAG_AUDIO_EOF, corr, NULL, 0);
            }
        }

        int rc = avcodec_receive_frame(as->dec_ctx, as->frame);
        if (rc == 0) {
            AVFrame *f = as->frame;
            if (f->nb_samples <= 0) {
                av_frame_unref(f);
                continue;
            }
            if (as->skip_until_ms > 0u) {
                int64_t pts = (f->best_effort_timestamp != AV_NOPTS_VALUE)
                    ? f->best_effort_timestamp
                    : f->pts;
                if (pts != AV_NOPTS_VALUE) {
                    AVStream *st = as->fmt_ctx->streams[as->stream_index];
                    uint64_t pts_ms = ticks_to_ms(
                        pts,
                        (uint32_t)st->time_base.num,
                        (uint32_t)st->time_base.den
                    );
                    if (pts_ms < as->skip_until_ms) {
                        av_frame_unref(f);
                        continue;
                    }
                }
                as->skip_until_ms = 0u;
            }
            if (as->sync_pts_on_next_frame) {
                int64_t pts = (f->best_effort_timestamp != AV_NOPTS_VALUE)
                    ? f->best_effort_timestamp
                    : f->pts;
                AVStream *st = as->fmt_ctx->streams[as->stream_index];
                uint64_t pts_ms = (pts != AV_NOPTS_VALUE)
                    ? ticks_to_ms(pts, (uint32_t)st->time_base.num, (uint32_t)st->time_base.den)
                    : as->seek_target_ms;
                as->emitted_frames = (uint64_t)(((__uint128_t)pts_ms * (__uint128_t)as->target_rate) / 1000u);
                as->sync_pts_on_next_frame = 0;
            }
            const uint8_t **in_data = (const uint8_t **)f->extended_data;
            int got = swr_convert(as->swr, &dst, (int)as->max_out_frames, in_data, f->nb_samples);
            av_frame_unref(f);
            if (got < 0) {
                return send_err(corr, HELPER_ERR_INVALID);
            }
            if (got > 0) {
                as->swr_has_extra = ((uint32_t)got == as->max_out_frames);
                return send_audio_chunk(as, corr, (uint32_t)got);
            }
            continue;
        }
        if (rc == AVERROR_EOF) {
            as->dec_eof = 1;
            continue;
        }
        if (rc != AVERROR(EAGAIN)) {
            return send_err(corr, HELPER_ERR_INVALID);
        }
        if (as->eof_sent) {
            as->dec_eof = 1;
            continue;
        }

        int pushed = 0;
        while (!pushed) {
            int pr = av_read_frame(as->fmt_ctx, as->pkt);
            if (pr == AVERROR_EOF) {
                as->eof_sent = 1;
                int sr = avcodec_send_packet(as->dec_ctx, NULL);
                if (sr < 0 && sr != AVERROR_EOF) {
                    return send_err(corr, HELPER_ERR_INVALID);
                }
                pushed = 1;
                break;
            }
            if (pr < 0) {
                if (as->reader.io_failed) {
                    return -1;
                }
                return send_err(corr, HELPER_ERR_INVALID);
            }
            if (as->pkt->stream_index != as->stream_index) {
                av_packet_unref(as->pkt);
                continue;
            }
            int sr = avcodec_send_packet(as->dec_ctx, as->pkt);
            av_packet_unref(as->pkt);
            if (sr < 0 && sr != AVERROR(EAGAIN)) {
                return send_err(corr, HELPER_ERR_INVALID);
            }
            pushed = 1;
        }
    }
}

static int handle_seek(
    VideoSession *vs,
    AudioSession *as,
    uint64_t corr,
    const uint8_t *payload,
    uint32_t plen
) {
    if (plen != SEEK_PAYLOAD_BYTES || (!vs->open && !as->open)) {
        return send_err(corr, HELPER_ERR_INVALID);
    }
    if (vs->active_lease_id != 0u || as->active_lease_id != 0u) {
        return send_err(corr, HELPER_ERR_QUOTA);
    }
    uint64_t position_ms = get_u64_le(payload);

    if (vs->open) {
        vs->reader.corr = corr;
        vs->reader.io_failed = 0;
        AVStream *st = vs->fmt_ctx->streams[vs->stream_index];
        int64_t target_ts = av_rescale_q((int64_t)position_ms, (AVRational){1, 1000}, st->time_base);
        int rc = -1;
        if (position_ms > 0u) {
            /* Salto rápido al primer keyframe >= position_ms para evitar decodificar
             * decenas/cientos de frames intermedios en el hilo de UI. */
            rc = av_seek_frame(vs->fmt_ctx, vs->stream_index, target_ts, 0);
        }
        if (rc < 0) {
            rc = av_seek_frame(vs->fmt_ctx, vs->stream_index, target_ts, AVSEEK_FLAG_BACKWARD);
        }
        if (rc < 0) {
            rc = av_seek_frame(vs->fmt_ctx, -1, (int64_t)position_ms * 1000, AVSEEK_FLAG_BACKWARD);
        }
        if (rc < 0) {
            if (vs->reader.io_failed) {
                return -1;
            }
            return send_err(corr, HELPER_ERR_IO);
        }
        avcodec_flush_buffers(vs->dec_ctx);
        vs->eof_sent = 0;
        vs->drain_done = 0;
        vs->skip_until_ms = position_ms;
        vs->generation++;
        if (vs->generation == 0u) vs->generation = 1u;
    }

    if (as->open) {
        as->reader.corr = corr;
        as->reader.io_failed = 0;
        AVStream *st = as->fmt_ctx->streams[as->stream_index];
        int64_t target_ts = av_rescale_q((int64_t)position_ms, (AVRational){1, 1000}, st->time_base);
        int rc = av_seek_frame(as->fmt_ctx, as->stream_index, target_ts, AVSEEK_FLAG_BACKWARD);
        if (rc < 0) {
            rc = av_seek_frame(as->fmt_ctx, -1, (int64_t)position_ms * 1000, AVSEEK_FLAG_BACKWARD);
        }
        if (rc < 0) {
            if (as->reader.io_failed) {
                return -1;
            }
            return send_err(corr, HELPER_ERR_IO);
        }
        avcodec_flush_buffers(as->dec_ctx);
        if (swr_init(as->swr) < 0) {
            return send_err(corr, HELPER_ERR_INVALID);
        }
        as->eof_sent = 0;
        as->dec_eof = 0;
        as->swr_has_extra = 0;
        as->drain_done = 0;
        as->sync_pts_on_next_frame = 1;
        as->seek_target_ms = position_ms;
        as->skip_until_ms = position_ms;
        as->generation++;
        if (as->generation == 0u) as->generation = 1u;
    }

    return send_frame(TAG_SEEK_OK, corr, NULL, 0);
}

static int handle_release_audio_frame(
    AudioSession *as,
    uint64_t corr,
    const uint8_t *payload,
    uint32_t plen
) {
    if (!as->open || plen != RELEASE_AUDIO_REQ_BYTES) {
        return send_err(corr, HELPER_ERR_INVALID);
    }
    uint64_t lease_id = get_u64_le(payload + 0);
    uint64_t gen = get_u64_le(payload + 8);
    if (as->active_lease_id == 0u || lease_id != as->active_lease_id || gen != as->generation) {
        return send_err(corr, HELPER_ERR_INVALID);
    }
    as->active_lease_id = 0u;
    return send_frame(TAG_RELEASE_OK, corr, NULL, 0);
}

typedef struct {
    struct jpeg_error_mgr pub;
    jmp_buf env;
} WasosJpegErrorMgr;

static void wasos_jpeg_error_exit(j_common_ptr cinfo) {
    WasosJpegErrorMgr *err = (WasosJpegErrorMgr *)cinfo->err;
    longjmp(err->env, 1);
}

static int decode_jpeg_rgba(
    const uint8_t *src,
    size_t src_len,
    uint32_t max_w,
    uint32_t max_h,
    uint32_t max_out_bytes,
    uint32_t *out_w,
    uint32_t *out_h,
    uint8_t **out_rgba,
    uint32_t *out_rgba_len
) {
    struct jpeg_decompress_struct cinfo;
    WasosJpegErrorMgr jerr;
    uint8_t *volatile rgba = NULL;
    uint8_t *volatile row_buf = NULL;
    cinfo.err = jpeg_std_error(&jerr.pub);
    jerr.pub.error_exit = wasos_jpeg_error_exit;
    if (setjmp(jerr.env)) {
        free(row_buf);
        free(rgba);
        jpeg_destroy_decompress(&cinfo);
        return HELPER_ERR_FORMAT;
    }
    jpeg_create_decompress(&cinfo);
    jpeg_mem_src(&cinfo, src, (unsigned long)src_len);
    if (jpeg_read_header(&cinfo, TRUE) != JPEG_HEADER_OK) {
        jpeg_destroy_decompress(&cinfo);
        return HELPER_ERR_FORMAT;
    }
    cinfo.out_color_space = JCS_RGB;
    jpeg_calc_output_dimensions(&cinfo);
    uint32_t w = (uint32_t)cinfo.output_width;
    uint32_t h = (uint32_t)cinfo.output_height;
    if (w == 0 || h == 0 || w > max_w || h > max_h) {
        jpeg_destroy_decompress(&cinfo);
        return HELPER_ERR_DIMENSIONS;
    }
    uint64_t total = (uint64_t)w * (uint64_t)h * 4u;
    if (total == 0 || total > max_out_bytes) {
        jpeg_destroy_decompress(&cinfo);
        return HELPER_ERR_QUOTA;
    }
    if (!jpeg_start_decompress(&cinfo) || cinfo.output_width != w ||
        cinfo.output_height != h || cinfo.output_components != 3) {
        jpeg_destroy_decompress(&cinfo);
        return HELPER_ERR_FORMAT;
    }
    rgba = (uint8_t *)malloc((size_t)total);
    row_buf = (uint8_t *)malloc((size_t)w * 3u);
    if (!rgba || !row_buf) {
        free(row_buf);
        free(rgba);
        jpeg_destroy_decompress(&cinfo);
        return HELPER_ERR_QUOTA;
    }
    for (uint32_t y = 0; y < h; y++) {
        JSAMPROW row_ptr = row_buf;
        if (jpeg_read_scanlines(&cinfo, &row_ptr, 1) != 1) {
            free(row_buf);
            free(rgba);
            jpeg_destroy_decompress(&cinfo);
            return HELPER_ERR_FORMAT;
        }
        uint8_t *dst = rgba + (size_t)y * (size_t)w * 4u;
        for (uint32_t x = 0; x < w; x++) {
            dst[x * 4u + 0u] = row_buf[x * 3u + 0u];
            dst[x * 4u + 1u] = row_buf[x * 3u + 1u];
            dst[x * 4u + 2u] = row_buf[x * 3u + 2u];
            dst[x * 4u + 3u] = 255u;
        }
    }
    (void)jpeg_finish_decompress(&cinfo);
    jpeg_destroy_decompress(&cinfo);
    free(row_buf);
    *out_w = w;
    *out_h = h;
    *out_rgba = rgba;
    *out_rgba_len = (uint32_t)total;
    return 0;
}

static int decode_webp_rgba(
    const uint8_t *src,
    size_t src_len,
    uint32_t max_w,
    uint32_t max_h,
    uint32_t max_out_bytes,
    uint32_t *out_w,
    uint32_t *out_h,
    uint8_t **out_rgba,
    uint32_t *out_rgba_len
) {
    int iw = 0, ih = 0;
    if (!WebPGetInfo(src, src_len, &iw, &ih) || iw <= 0 || ih <= 0) {
        return HELPER_ERR_FORMAT;
    }
    uint32_t w = (uint32_t)iw;
    uint32_t h = (uint32_t)ih;
    if (w > max_w || h > max_h) {
        return HELPER_ERR_DIMENSIONS;
    }
    uint64_t total = (uint64_t)w * (uint64_t)h * 4u;
    if (total == 0 || total > max_out_bytes) {
        return HELPER_ERR_QUOTA;
    }
    uint8_t *rgba = (uint8_t *)malloc((size_t)total);
    if (!rgba) {
        return HELPER_ERR_QUOTA;
    }
    if (!WebPDecodeRGBAInto(src, src_len, rgba, (size_t)total, (int)(w * 4u))) {
        free(rgba);
        return HELPER_ERR_FORMAT;
    }
    *out_w = w;
    *out_h = h;
    *out_rgba = rgba;
    *out_rgba_len = (uint32_t)total;
    return 0;
}

/*
 * Payload de entrada (`TAG_DECODE_IMAGE`):
 *   [0..4)  max_width (u32 LE)
 *   [4..8)  max_height (u32 LE)
 *   [8..12) encoded_len (u32 LE)
 *   [12..)  bytes JPEG o WebP
 *
 * Payload de salida (`TAG_IMAGE_OK`):
 *   [0..4)  width (u32 LE)
 *   [4..8)  height (u32 LE)
 *   [8..12) rgba_len (u32 LE)
 *   [12..)  píxeles RGBA8 (width * height * 4)
 */
static int handle_decode_image(uint64_t corr, const uint8_t *payload, uint32_t plen, uint32_t max_payload) {
    const uint32_t hdr_bytes = 12u;
    if (plen < hdr_bytes) {
        return send_err(corr, HELPER_ERR_INVALID);
    }
    uint32_t max_w = get_u32_le(payload + 0);
    uint32_t max_h = get_u32_le(payload + 4);
    uint32_t enc_len = get_u32_le(payload + 8);
    if (max_w == 0 || max_h == 0 || max_w > 4096u || max_h > 4096u) {
        return send_err(corr, HELPER_ERR_DIMENSIONS);
    }
    if (enc_len == 0 || enc_len > plen - hdr_bytes) {
        return send_err(corr, HELPER_ERR_INVALID);
    }
    if (max_payload <= hdr_bytes) {
        return send_err(corr, HELPER_ERR_QUOTA);
    }
    const uint8_t *enc = payload + hdr_bytes;
    uint32_t max_out_bytes = max_payload - hdr_bytes;
    uint32_t w = 0, h = 0, rgba_len = 0;
    uint8_t *rgba = NULL;
    int err = HELPER_ERR_UNSUPPORTED;

    if (enc_len >= 3u && enc[0] == 0xFFu && enc[1] == 0xD8u && enc[2] == 0xFFu) {
        err = decode_jpeg_rgba(enc, (size_t)enc_len, max_w, max_h, max_out_bytes, &w, &h, &rgba, &rgba_len);
    } else if (enc_len >= 12u
        && memcmp(enc, "RIFF", 4) == 0
        && memcmp(enc + 8, "WEBP", 4) == 0) {
        err = decode_webp_rgba(enc, (size_t)enc_len, max_w, max_h, max_out_bytes, &w, &h, &rgba, &rgba_len);
    }
    if (err != 0) {
        free(rgba);
        return send_err(corr, (uint32_t)err);
    }

    uint32_t out_len = hdr_bytes + rgba_len;
    uint8_t *reply = (uint8_t *)malloc((size_t)out_len);
    if (!reply) {
        free(rgba);
        return send_err(corr, HELPER_ERR_QUOTA);
    }
    put_u32_le(reply + 0, w);
    put_u32_le(reply + 4, h);
    put_u32_le(reply + 8, rgba_len);
    memcpy(reply + hdr_bytes, rgba, (size_t)rgba_len);
    free(rgba);
    int rc = send_frame(TAG_IMAGE_OK, corr, reply, out_len);
    free(reply);
    return rc;
}

int main(void) {
    av_log_set_level(AV_LOG_QUIET);

    if (apply_sandbox() != 0) {
        return 10;
    }

    uint32_t max_payload = MAX_ALLOWED_PAYLOAD;
    int greeted = 0;
    VideoSession vs;
    memset(&vs, 0, sizeof(vs));
    AudioSession as;
    memset(&as, 0, sizeof(as));

    for (;;) {
        Header hdr;
        uint8_t *payload = NULL;
        if (recv_frame(&hdr, &payload, max_payload) != 0) {
            break;
        }

        if (hdr.tag == TAG_HELLO) {
            if (hdr.payload_len != 6u) {
                free(payload);
                (void)send_err(hdr.correlation, HELPER_ERR_INVALID);
                break;
            }
            uint16_t client_ver = get_u16_le(payload);
            uint32_t client_max = get_u32_le(payload + 2);
            free(payload);
            if (client_ver != HELPER_PROTOCOL_VERSION || client_max == 0) {
                (void)send_err(hdr.correlation, HELPER_ERR_UNSUPPORTED);
                break;
            }
            if (client_max < max_payload) {
                max_payload = client_max;
            }
            uint8_t reply[6];
            put_u16_le(reply, HELPER_PROTOCOL_VERSION);
            put_u32_le(reply + 2, max_payload);
            if (send_frame(TAG_HELLO_OK, hdr.correlation, reply, sizeof(reply)) != 0) {
                break;
            }
            greeted = 1;
        } else if (hdr.tag == TAG_BYE) {
            free(payload);
            (void)send_frame(TAG_BYE_OK, hdr.correlation, NULL, 0);
            break;
        } else if (hdr.tag == TAG_OPEN_MP4 && greeted) {
            int rc = handle_open_mp4(hdr.correlation, payload, hdr.payload_len, max_payload);
            free(payload);
            if (rc != 0) {
                break;
            }
        } else if (hdr.tag == TAG_OPEN_VIDEO && greeted) {
            int rc = handle_open_video(&vs, hdr.correlation, payload, hdr.payload_len, max_payload);
            free(payload);
            if (rc != 0) {
                break;
            }
        } else if (hdr.tag == TAG_NEXT_VIDEO_FRAME && greeted) {
            free(payload);
            if (handle_next_video_frame(&vs, hdr.correlation, hdr.payload_len) != 0) {
                break;
            }
        } else if (hdr.tag == TAG_RELEASE_VIDEO_FRAME && greeted) {
            int rc = handle_release_video_frame(&vs, hdr.correlation, payload, hdr.payload_len);
            free(payload);
            if (rc != 0) {
                break;
            }
        } else if (hdr.tag == TAG_OPEN_AUDIO && greeted) {
            int rc = handle_open_audio(&as, hdr.correlation, payload, hdr.payload_len, max_payload);
            free(payload);
            if (rc != 0) {
                break;
            }
        } else if (hdr.tag == TAG_NEXT_AUDIO_FRAME && greeted) {
            free(payload);
            if (handle_next_audio_frame(&as, hdr.correlation, hdr.payload_len) != 0) {
                break;
            }
        } else if (hdr.tag == TAG_RELEASE_AUDIO_FRAME && greeted) {
            int rc = handle_release_audio_frame(&as, hdr.correlation, payload, hdr.payload_len);
            free(payload);
            if (rc != 0) {
                break;
            }
        } else if (hdr.tag == TAG_SEEK && greeted) {
            int rc = handle_seek(&vs, &as, hdr.correlation, payload, hdr.payload_len);
            free(payload);
            if (rc != 0) {
                break;
            }
        } else if (hdr.tag == TAG_DECODE_IMAGE && greeted) {
            int rc = handle_decode_image(hdr.correlation, payload, hdr.payload_len, max_payload);
            free(payload);
            if (rc != 0) {
                break;
            }
        } else {
            free(payload);
            (void)send_err(hdr.correlation, HELPER_ERR_INVALID);
            break;
        }
    }

    audio_session_close(&as);
    video_session_close(&vs);
    return 0;
}
