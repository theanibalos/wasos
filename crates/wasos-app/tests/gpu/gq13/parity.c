typedef signed int i32;
typedef unsigned int u32;
typedef signed long long i64;
typedef unsigned long long u64;
typedef unsigned char u8;

#define IMPORT(name) __attribute__((import_module("wasos_v1"), import_name(name)))
IMPORT("surface_present") i32 surface_present(i32 ptr, i32 w, i32 h);
IMPORT("io_submit") i32 io_submit(i32 sq_ptr, i32 count);
IMPORT("io_poll") i32 io_poll(i32 cq_ptr, i32 max_count);
IMPORT("io_cancel") i32 io_cancel(i64 req_id);
IMPORT("handle_close") i32 handle_close(i64 handle);
IMPORT("gpu_caps") i32 gpu_caps(i32 out_ptr, i32 out_cap);
IMPORT("gpu_create") i64 gpu_create(i32 kind, i32 desc_ptr, i32 desc_len);
IMPORT("gpu_write") i32 gpu_write(i64 handle, i64 dst_offset, i32 data_ptr, i32 data_len, i32 meta_ptr, i32 meta_len);
IMPORT("gpu_copy") i32 gpu_copy(i64 src, i64 dst, i32 desc_ptr, i32 desc_len);
IMPORT("gpu_submit") i64 gpu_submit(i32 cmd_ptr, i32 cmd_len, i32 flags);

enum {
    GPU_CREATE_BUFFER = 1,
    GPU_CREATE_TEXTURE = 2,
    GPU_CREATE_RENDER_TARGET = 3,
    GPU_CREATE_BIND_GROUP = 4,
    GPU_CREATE_SHADER = 5,
    GPU_CREATE_COMPUTE_PIPELINE = 9,
    IO_OP_GPU_READ_BUFFER = 50,
    IO_OP_GPU_READ_TEXTURE = 51,
};

static const char WGSL_INC[] =
    "@group(0) @binding(0) var<storage, read_write> v: array<u32>;\n"
    "@compute @workgroup_size(1) fn main() { v[0] = v[0] + 1u; }\n";

static u8 g_caps[136];
static u8 g_out[256];
static u8 g_cmd[32];
static i64 g_buf;
static i64 g_tex;
static i64 g_depth;
static u64 g_next_req_id = 1;
static u64 g_rid_buf;
static u64 g_rid_tex;
static i32 g_buf_done;
static i32 g_tex_done;
static i32 g_phase;
static u32 g_after_inc;
static u32 g_after_write;
static u8 g_buf_read[4];
static u8 g_tmp_read[4];
static u8 g_crop[24];
static i32 g_errs[6];

static void put_u16(u8 *p, u32 v) {
    p[0] = (u8)(v & 0xffu);
    p[1] = (u8)((v >> 8) & 0xffu);
}

static void put_u32(u8 *p, u32 v) {
    p[0] = (u8)(v & 0xffu);
    p[1] = (u8)((v >> 8) & 0xffu);
    p[2] = (u8)((v >> 16) & 0xffu);
    p[3] = (u8)((v >> 24) & 0xffu);
}

static void put_u64(u8 *p, u64 v) {
    put_u32(p, (u32)(v & 0xffffffffu));
    put_u32(p + 4, (u32)(v >> 32));
}

static u32 get_u32(const u8 *p) {
    return (u32)p[0] | ((u32)p[1] << 8) | ((u32)p[2] << 16) | ((u32)p[3] << 24);
}

static i32 get_i32(const u8 *p) {
    return (i32)get_u32(p);
}

static u64 get_u64(const u8 *p) {
    return (u64)get_u32(p) | ((u64)get_u32(p + 4) << 32);
}

static void zero_bytes(u8 *p, u32 n) {
    for (u32 i = 0; i < n; i++) p[i] = 0;
}

static u64 fill_sq(u8 *sq, u32 op, i64 handle, i64 offset, u64 arg0, u64 arg1, u32 out_ptr, u32 out_cap) {
    u64 id = g_next_req_id++;
    zero_bytes(sq, 64);
    put_u64(&sq[0], id);
    put_u16(&sq[8], op);
    put_u64(&sq[16], (u64)handle);
    put_u64(&sq[24], (u64)offset);
    put_u64(&sq[32], arg0);
    put_u64(&sq[40], arg1);
    put_u32(&sq[56], out_ptr);
    put_u32(&sq[60], out_cap);
    return id;
}

static i32 build_inc_cmd(i32 cp, i32 bg) {
    /* Cabecera 0x82 + u16 len LE + BeginComputePass(13) + SetComputePipeline(14)
       + SetBindGroup(12) + DispatchWorkgroups(15) + EndComputePass(16). */
    i32 p = 3;
    g_cmd[p++] = 13;
    g_cmd[p++] = 14; put_u32(&g_cmd[p], (u32)cp); p += 4;
    g_cmd[p++] = 12; put_u32(&g_cmd[p], 0u); p += 4; put_u32(&g_cmd[p], (u32)bg); p += 4;
    g_cmd[p++] = 15; put_u32(&g_cmd[p], 1u); p += 4; put_u32(&g_cmd[p], 1u); p += 4; put_u32(&g_cmd[p], 1u); p += 4;
    g_cmd[p++] = 16;
    i32 body = p - 3;
    g_cmd[0] = 0x82;
    g_cmd[1] = (u8)(body & 0xff);
    g_cmd[2] = (u8)((body >> 8) & 0xff);
    return p;
}

void wasos_init(i32 w, i32 h) {
    (void)w; (void)h;
    i32 caps_n = gpu_caps((i32)g_caps, 136);
    if (caps_n != 136) __builtin_trap();

    u32 buf_desc[2] = { 4u, 16u };
    g_buf = gpu_create(GPU_CREATE_BUFFER, (i32)buf_desc, 8);
    if (g_buf <= 0) __builtin_trap();
    u32 zero = 0u;
    if (gpu_write(g_buf, 0, (i32)&zero, 4, 0, 0) != 0) __builtin_trap();

    u32 bg_desc[6] = { 1u, 0u, 3u, (u32)g_buf, 0u, 0u };
    i64 bg = gpu_create(GPU_CREATE_BIND_GROUP, (i32)bg_desc, 24);
    if (bg <= 0) __builtin_trap();
    i64 sh = gpu_create(GPU_CREATE_SHADER, (i32)WGSL_INC, (i32)(sizeof(WGSL_INC) - 1));
    if (sh <= 0) __builtin_trap();

    u8 cp_desc[20];
    put_u32(&cp_desc[0], (u32)sh);
    put_u32(&cp_desc[4], 4u);
    put_u32(&cp_desc[8], 1u);
    put_u32(&cp_desc[12], (u32)bg);
    cp_desc[16] = 'm'; cp_desc[17] = 'a'; cp_desc[18] = 'i'; cp_desc[19] = 'n';
    i64 cp = gpu_create(GPU_CREATE_COMPUTE_PIPELINE, (i32)cp_desc, 20);
    if (cp <= 0) __builtin_trap();

    i32 cmd_len = build_inc_cmd((i32)cp, (i32)bg);
    if (gpu_submit((i32)g_cmd, cmd_len, 0) != 0) __builtin_trap();
    if (gpu_submit((i32)g_cmd, cmd_len, 0) != 0) __builtin_trap();

    /* Errores de contrato */
    u8 sq[128];
    u8 cq[32];
    u64 id0 = fill_sq(sq, IO_OP_GPU_READ_BUFFER, g_buf, 2, 0u, 0u, (u32)g_tmp_read, 4u);
    if (io_submit((i32)sq, 1) != 1) __builtin_trap();
    if (io_poll((i32)cq, 1) != 1 || get_u64(&cq[0]) != id0) __builtin_trap();
    g_errs[0] = get_i32(&cq[8]);

    u64 id1 = fill_sq(sq, IO_OP_GPU_READ_BUFFER, g_buf, 0, 0u, 0u, (u32)g_out, 4u * 1024u * 1024u + 4u);
    if (io_submit((i32)sq, 1) != 1) __builtin_trap();
    if (io_poll((i32)cq, 1) != 1 || get_u64(&cq[0]) != id1) __builtin_trap();
    g_errs[1] = get_i32(&cq[8]);

    u32 tex_desc[3] = { 4u, 4u, 1u };
    g_tex = gpu_create(GPU_CREATE_TEXTURE, (i32)tex_desc, 12);
    if (g_tex <= 0) __builtin_trap();
    u32 depth_desc[3] = { 4u, 4u, 3u };
    g_depth = gpu_create(GPU_CREATE_RENDER_TARGET, (i32)depth_desc, 12);
    if (g_depth <= 0) __builtin_trap();

    u32 copy_desc[6] = { 0u, 0u, 0u, 0u, 1u, 1u };
    g_errs[2] = gpu_copy(g_tex, g_tex, (i32)copy_desc, 24);

    u64 id3 = fill_sq(sq, IO_OP_GPU_READ_TEXTURE, g_depth, 0, 0u, 1ULL | (1ULL << 32), (u32)g_tmp_read, 4u);
    if (io_submit((i32)sq, 1) != 1) __builtin_trap();
    if (io_poll((i32)cq, 1) != 1 || get_u64(&cq[0]) != id3) __builtin_trap();
    g_errs[3] = get_i32(&cq[8]);

    /* Subir recorte impar 3x2 RGBA8 en (1, 1) */
    for (u32 y = 0; y < 2; y++) {
        for (u32 x = 0; x < 3; x++) {
            u32 idx = (y * 3 + x) * 4;
            g_crop[idx + 0] = (u8)(15u + x * 80u + y * 5u);
            g_crop[idx + 1] = (u8)(40u + y * 120u + x * 11u);
            g_crop[idx + 2] = (u8)(90u + x * 33u + y * 27u);
            g_crop[idx + 3] = (u8)(0x44u + y * 0x55u + x * 0x11u);
        }
    }
    u32 tex_meta[5] = { 1u, 1u, 3u, 2u, 12u };
    if (gpu_write(g_tex, 0, (i32)g_crop, 24, (i32)tex_meta, 20) != 0) __builtin_trap();

    /* Cancelación de lectura en vuelo y doble cancelación */
    u64 cancel_id = fill_sq(sq, IO_OP_GPU_READ_BUFFER, g_buf, 0, 0u, 0u, (u32)g_tmp_read, 4u);
    if (io_submit((i32)sq, 1) != 1) __builtin_trap();
    if (io_cancel((i64)cancel_id) != 0) __builtin_trap();
    g_errs[5] = io_cancel((i64)cancel_id);
    if (io_poll((i32)cq, 1) != 1 || get_u64(&cq[0]) != cancel_id) __builtin_trap();
    g_errs[4] = get_i32(&cq[8]);

    zero_bytes(g_crop, 24);
    g_rid_buf = fill_sq(&sq[0], IO_OP_GPU_READ_BUFFER, g_buf, 0, 0u, 0u, (u32)g_buf_read, 4u);
    g_rid_tex = fill_sq(&sq[64], IO_OP_GPU_READ_TEXTURE, g_tex, 0, 1ULL | (1ULL << 32), 3ULL | (2ULL << 32), (u32)g_crop, 24u);
    if (io_submit((i32)sq, 2) != 2) __builtin_trap();
    g_buf_done = 0;
    g_tex_done = 0;
    g_phase = 0;
}

void wasos_frame(i32 t) {
    (void)t;
    u8 cqs[128];
    if (g_phase == 0) {
        i32 n = io_poll((i32)cqs, 4);
        if (n < 0) __builtin_trap();
        for (i32 i = 0; i < n; i++) {
            u8 *c = &cqs[i * 32];
            u64 rid = get_u64(&c[0]);
            i32 status = get_i32(&c[8]);
            u32 val = get_u32(&c[16]);
            if (rid == g_rid_buf) {
                if (status != 0 || val != 4u) __builtin_trap();
                g_buf_done = 1;
            } else if (rid == g_rid_tex) {
                if (status != 0 || val != 24u) __builtin_trap();
                g_tex_done = 1;
            }
        }
        if (g_buf_done && g_tex_done) {
            g_after_inc = get_u32(g_buf_read);
            u32 ten = 10u;
            if (gpu_write(g_buf, 0, (i32)&ten, 4, 0, 0) != 0) __builtin_trap();
            u8 sq[64];
            g_rid_buf = fill_sq(sq, IO_OP_GPU_READ_BUFFER, g_buf, 0, 0u, 0u, (u32)g_buf_read, 4u);
            if (io_submit((i32)sq, 1) != 1) __builtin_trap();
            g_phase = 1;
        }
    } else if (g_phase == 1) {
        i32 n = io_poll((i32)cqs, 4);
        if (n < 0) __builtin_trap();
        for (i32 i = 0; i < n; i++) {
            u8 *c = &cqs[i * 32];
            if (get_u64(&c[0]) == g_rid_buf) {
                if (get_i32(&c[8]) != 0 || get_u32(&c[16]) != 4u) __builtin_trap();
                g_after_write = get_u32(g_buf_read);
                if (handle_close(g_depth) != 0) __builtin_trap();
                /* Empaquetar salida determinista en 64x1 RGBA (256 B):
                   [0..136] caps (revision en 128..136 puesta a 0 para comparar entre sesiones),
                   [136..140] after_inc, [140..144] after_write,
                   [144..168] errs[0..6], [168..192] crop 3x2 exportado,
                   [252] = 0xAB marcador de finalizado */
                for (u32 j = 0; j < 128; j++) g_out[j] = g_caps[j];
                for (u32 j = 128; j < 136; j++) g_out[j] = 0;
                put_u32(&g_out[136], g_after_inc);
                put_u32(&g_out[140], g_after_write);
                for (u32 j = 0; j < 6; j++) put_u32(&g_out[144 + j * 4], (u32)g_errs[j]);
                for (u32 j = 0; j < 24; j++) g_out[168 + j] = g_crop[j];
                g_out[252] = 0xAB;
                g_phase = 2;
            }
        }
    }
    surface_present((i32)g_out, 64, 1);
}
