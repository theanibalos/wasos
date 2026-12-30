typedef signed int i32;
typedef unsigned int u32;
typedef signed long long i64;
typedef unsigned char u8;

#define IMPORT(name) __attribute__((import_module("wasos_v0"), import_name(name)))
IMPORT("surface_present") i32 surface_present(i32 ptr, i32 w, i32 h);
IMPORT("gpu_caps") i32 gpu_caps(i32 out_ptr, i32 out_len);
IMPORT("gpu_create_buffer") i32 gpu_create_buffer(i32 usage, i32 size);
IMPORT("gpu_write_buffer") i32 gpu_write_buffer(i32 h, i32 off, i32 ptr, i32 len);
IMPORT("gpu_read_buffer") i32 gpu_read_buffer(i32 h, i32 off, i32 dst, i32 len);
IMPORT("gpu_create_texture") i32 gpu_create_texture(i32 w, i32 h, i32 fmt);
IMPORT("gpu_create_render_target") i32 gpu_create_render_target(i32 w, i32 h, i32 fmt);
IMPORT("gpu_write_texture_region") i32 gpu_write_texture_region(i32 h, i32 x, i32 y, i32 w, i32 ht, i32 stride, i32 ptr, i32 len);
IMPORT("gpu_copy_texture") i32 gpu_copy_texture(i32 src, i32 sx, i32 sy, i32 dst, i32 dx, i32 dy, i32 w, i32 h);
IMPORT("gpu_create_bind_group") i32 gpu_create_bind_group(i32 ptr, i32 count);
IMPORT("gpu_create_shader") i32 gpu_create_shader(i32 ptr, i32 len);
IMPORT("gpu_create_compute_pipeline") i32 gpu_create_compute_pipeline(i32 sh, i32 ent, i32 elen, i32 bgs, i32 bcount);
IMPORT("gpu_submit") i32 gpu_submit(i32 ptr, i32 len);
IMPORT("gpu_read_start") i64 gpu_read_start(i32 h, i32 off, i32 len);
IMPORT("gpu_read_texture_start") i64 gpu_read_texture_start(i32 h, i32 x, i32 y, i32 w, i32 h2);
IMPORT("gpu_read_poll") i32 gpu_read_poll(i64 id);
IMPORT("gpu_read_take") i32 gpu_read_take(i64 id, i32 dst, i32 cap);

static const char WGSL_INC[] =
    "@group(0) @binding(0) var<storage, read_write> v: array<u32>;\n"
    "@compute @workgroup_size(1) fn main() { v[0] = v[0] + 1u; }\n";
static const char ENTRY[] = "main";

static u8 g_caps[136];
static u8 g_out[256];
static u8 g_cmd[32];
static i32 g_buf;
static i32 g_tex;
static i32 g_depth;
static i64 g_rid_buf;
static i64 g_rid_tex;
static i32 g_phase;
static u32 g_after_inc;
static u32 g_after_write;
static u8 g_crop[24];
static i32 g_errs[6];

static void put_u32(u8 *p, u32 v) {
    p[0] = (u8)(v & 0xffu);
    p[1] = (u8)((v >> 8) & 0xffu);
    p[2] = (u8)((v >> 16) & 0xffu);
    p[3] = (u8)((v >> 24) & 0xffu);
}

static u32 get_u32(const u8 *p) {
    return (u32)p[0] | ((u32)p[1] << 8) | ((u32)p[2] << 16) | ((u32)p[3] << 24);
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

    g_buf = gpu_create_buffer(4, 16);
    u32 zero = 0u;
    if (gpu_write_buffer(g_buf, 0, (i32)&zero, 4) != 0) __builtin_trap();

    u32 bg_entry[3] = { 0u, 3u, (u32)g_buf };
    i32 bg = gpu_create_bind_group((i32)bg_entry, 1);
    i32 sh = gpu_create_shader((i32)WGSL_INC, (i32)(sizeof(WGSL_INC) - 1));
    i32 bgs[1] = { bg };
    i32 cp = gpu_create_compute_pipeline(sh, (i32)ENTRY, 4, (i32)bgs, 1);
    i32 cmd_len = build_inc_cmd(cp, bg);
    if (gpu_submit((i32)g_cmd, cmd_len) != 0) __builtin_trap();
    if (gpu_submit((i32)g_cmd, cmd_len) != 0) __builtin_trap();

    /* Errores de contrato */
    g_errs[0] = (i32)gpu_read_start(g_buf, 2, 4);
    g_errs[1] = gpu_read_buffer(g_buf, 0, (i32)g_out, 4 * 1024 * 1024 + 4);

    g_tex = gpu_create_texture(4, 4, 1);
    g_depth = gpu_create_render_target(4, 4, 3);
    g_errs[2] = gpu_copy_texture(g_tex, 0, 0, g_tex, 0, 0, 1, 1);
    g_errs[3] = (i32)gpu_read_texture_start(g_depth, 0, 0, 1, 1);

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
    if (gpu_write_texture_region(g_tex, 1, 1, 3, 2, 12, (i32)g_crop, 24) != 0) __builtin_trap();
    g_rid_buf = gpu_read_start(g_buf, 0, 4);
    g_rid_tex = gpu_read_texture_start(g_tex, 1, 1, 3, 2);
    g_phase = 0;
}

void wasos_frame(i32 t) {
    (void)t;
    if (g_phase == 0) {
        if (gpu_read_poll(g_rid_buf) == 1 && gpu_read_poll(g_rid_tex) == 1) {
            u8 tmp[24];
            g_errs[4] = gpu_read_take(g_rid_buf, (i32)tmp, 2);
            if (gpu_read_take(g_rid_buf, (i32)tmp, 4) != 4) __builtin_trap();
            g_after_inc = get_u32(tmp);
            g_errs[5] = gpu_read_poll(g_rid_buf);
            if (gpu_read_take(g_rid_tex, (i32)g_crop, 24) != 24) __builtin_trap();
            u32 ten = 10u;
            if (gpu_write_buffer(g_buf, 0, (i32)&ten, 4) != 0) __builtin_trap();
            g_rid_buf = gpu_read_start(g_buf, 0, 4);
            g_phase = 1;
        }
    } else if (g_phase == 1) {
        if (gpu_read_poll(g_rid_buf) == 1) {
            u8 tmp[4];
            if (gpu_read_take(g_rid_buf, (i32)tmp, 4) != 4) __builtin_trap();
            g_after_write = get_u32(tmp);
            /* Empaquetar salida determinista en 64x1 RGBA (256 B):
               [0..136] caps (revision en 128..136 puesta a 0 para comparar entre sesiones),
               [136..140] after_inc, [140..144] after_write,
               [144..168] errs[0..6], [168..192] crop 3x2 exportado,
               [252] = 0xAB marcador de finalizado */
            for (u32 i = 0; i < 128; i++) g_out[i] = g_caps[i];
            for (u32 i = 128; i < 136; i++) g_out[i] = 0;
            put_u32(&g_out[136], g_after_inc);
            put_u32(&g_out[140], g_after_write);
            for (u32 i = 0; i < 6; i++) put_u32(&g_out[144 + i * 4], (u32)g_errs[i]);
            for (u32 i = 0; i < 24; i++) g_out[168 + i] = g_crop[i];
            g_out[252] = 0xAB;
            g_phase = 2;
        }
    }
    surface_present((i32)g_out, 64, 1);
}
