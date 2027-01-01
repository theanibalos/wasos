use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use wasos_protocol::{
    AbiLimits, GPU_BATCH_HEADER, GPU_BATCH_VERSION, GPU_MAX_ASYNC_READ_BYTES_GLOBAL,
    GPU_MAX_ASYNC_READ_BYTES_PER_SESSION, GPU_MAX_ASYNC_READS_GLOBAL,
    GPU_MAX_ASYNC_READS_PER_SESSION, GPU_MAX_BIND_GROUP_ENTRIES, GPU_MAX_BIND_GROUPS_PER_PIPELINE,
    GPU_MAX_BUFFER_BYTES, GPU_MAX_CMD_BYTES, GPU_MAX_FILE_UPLOAD_BYTES, GPU_MAX_READBACK_BYTES,
    GPU_MAX_RETAINED_TICKETS_PER_SESSION, GPU_MAX_SHADER_BYTES, GPU_MAX_TEXTURE_DIMENSION,
    GPU_PIPELINE_FLAG_ALPHA_BLEND, GPU_PIPELINE_FLAG_CULL_BACK, GPU_PIPELINE_FLAG_DEPTH_TEST,
    GPU_PIPELINE_FLAG_LINE_LIST, GPU_TEXTURE_COPY_ROW_ALIGNMENT, GpuBindEntryKind, GpuBufferUsage,
    GpuCompletionStatus, GpuEffectiveCaps, GpuError, GpuReadStatus, GpuTextureFormat,
    GpuVertexLayout, Rect, VerifiedOrigin, validate_gpu_batch,
};
use wasos_worker::{ValidatedAbiModule, diagnose_abi_module};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("raíz del workspace")
        .to_path_buf()
}

fn load_contract() -> Value {
    let path = repo_root().join("docs/abi/wasos_v1_gpu.json");
    let text = std::fs::read_to_string(&path).expect("leer docs/abi/wasos_v1_gpu.json");
    serde_json::from_str(&text).expect("parsear docs/abi/wasos_v1_gpu.json")
}

fn build_wat_for_imports(module_name: &str, imports: &[(&str, &[&str], &[&str])]) -> Vec<u8> {
    let mut wat = String::from("(module\n");
    for (name, params, results) in imports {
        wat.push_str(&format!(r#"  (import "{module_name}" "{name}" (func"#));
        if !params.is_empty() {
            wat.push_str(" (param");
            for p in *params {
                wat.push(' ');
                wat.push_str(p);
            }
            wat.push(')');
        }
        if !results.is_empty() {
            wat.push_str(" (result");
            for r in *results {
                wat.push(' ');
                wat.push_str(r);
            }
            wat.push(')');
        }
        wat.push_str("))\n");
    }
    wat.push_str(
        "  (memory (export \"memory\") 1)\n\
         (func (export \"wasos_init\") (param i32 i32))\n\
         (func (export \"wasos_frame\") (param i32))\n)\n",
    );
    wat::parse_str(&wat).unwrap_or_else(|e| panic!("WAT inválido: {e}\n{wat}"))
}

fn verify_contract_spec(spec: &Value) -> Result<(), String> {
    if spec["schema_version"].as_u64() != Some(1) {
        return Err("schema_version divergente".into());
    }
    if spec["module"].as_str() != Some(wasos_protocol::ABI_MODULE) {
        return Err("module divergente".into());
    }
    let retired_mods = spec["retired_modules"]
        .as_array()
        .ok_or("faltan retired_modules")?;
    if !retired_mods.iter().any(|v| v.as_str() == Some("wasos_v0")) {
        return Err("wasos_v0 debe figurar en retired_modules".into());
    }
    let bl = &spec["binary_layout"];
    if bl["endianness"].as_str() != Some("little") {
        return Err("endianness divergente".into());
    }
    if bl["sq_entry_bytes"].as_u64() != Some(64) || bl["cq_entry_bytes"].as_u64() != Some(32) {
        return Err("sq_entry_bytes/cq_entry_bytes divergente".into());
    }
    if bl["gpu_batch_version"].as_u64() != Some(GPU_BATCH_VERSION as u64) {
        return Err("gpu_batch_version divergente".into());
    }
    if bl["gpu_batch_header_bytes"].as_u64() != Some(GPU_BATCH_HEADER as u64) {
        return Err("gpu_batch_header_bytes divergente".into());
    }
    if bl["gpu_effective_caps_bytes"].as_u64() != Some(GpuEffectiveCaps::BYTES as u64) {
        return Err("gpu_effective_caps_bytes divergente".into());
    }
    // Comprobar disposición exacta de gpu_effective_caps sin huecos ni solapes.
    let mut cursor = 0u64;
    for field in bl["gpu_effective_caps_fields"]
        .as_array()
        .ok_or("faltan gpu_effective_caps_fields")?
    {
        let off = field["offset"].as_u64().ok_or("offset inválido")?;
        let size = match field["type"].as_str() {
            Some("u32") => 4u64,
            Some("u64") => 8u64,
            other => return Err(format!("tipo desconocido en caps: {other:?}")),
        };
        if off != cursor {
            return Err(format!(
                "hueco o solape en gpu_effective_caps campo {}: esperado {cursor}, obtenido {off}",
                field["name"]
            ));
        }
        cursor += size;
    }
    if cursor != GpuEffectiveCaps::BYTES as u64 {
        return Err(format!(
            "tamaño total gpu_effective_caps divergente: {cursor}"
        ));
    }

    // Comprobar flags de operaciones y formatos.
    for (name, val) in [
        ("OP_RENDER", GpuEffectiveCaps::OP_RENDER),
        ("OP_COMPUTE", GpuEffectiveCaps::OP_COMPUTE),
        ("OP_STORAGE", GpuEffectiveCaps::OP_STORAGE),
        ("OP_READBACK", GpuEffectiveCaps::OP_READBACK),
        ("OP_VIDEO", GpuEffectiveCaps::OP_VIDEO),
        ("OP_FILE_UPLOAD", GpuEffectiveCaps::OP_FILE_UPLOAD),
        ("OP_ASYNC_COMPLETION", GpuEffectiveCaps::OP_ASYNC_COMPLETION),
        ("OP_ASYNC_READ", GpuEffectiveCaps::OP_ASYNC_READ),
        ("OP_TEXTURE_REGION", GpuEffectiveCaps::OP_TEXTURE_REGION),
        ("OP_BUFFER_COPY", GpuEffectiveCaps::OP_BUFFER_COPY),
        ("OP_TEXTURE_COPY", GpuEffectiveCaps::OP_TEXTURE_COPY),
        ("OP_TEXTURE_EXPORT", GpuEffectiveCaps::OP_TEXTURE_EXPORT),
    ] {
        if bl["op_flags"][name].as_u64() != Some(val as u64) {
            return Err(format!("op_flags.{name} divergente"));
        }
    }
    for (name, val) in [
        ("FMT_RGBA8_UNORM", GpuEffectiveCaps::FMT_RGBA8_UNORM),
        ("FMT_R8_UNORM", GpuEffectiveCaps::FMT_R8_UNORM),
        ("FMT_DEPTH32_FLOAT", GpuEffectiveCaps::FMT_DEPTH32_FLOAT),
    ] {
        if bl["fmt_flags"][name].as_u64() != Some(val as u64) {
            return Err(format!("fmt_flags.{name} divergente"));
        }
    }

    // Comprobar enums y límites contra wasos-protocol.
    for (name, val) in [
        ("Vertex", GpuBufferUsage::Vertex as u64),
        ("Uniform", GpuBufferUsage::Uniform as u64),
        ("Index", GpuBufferUsage::Index as u64),
        ("Storage", GpuBufferUsage::Storage as u64),
    ] {
        if bl["buffer_usages"][name].as_u64() != Some(val) {
            return Err(format!("buffer_usages.{name} divergente"));
        }
    }
    for (name, fmt) in [
        ("Rgba8Unorm", GpuTextureFormat::Rgba8Unorm),
        ("R8Unorm", GpuTextureFormat::R8Unorm),
        ("Depth32Float", GpuTextureFormat::Depth32Float),
    ] {
        let entry = &bl["texture_formats"][name];
        if entry["id"].as_u64() != Some(fmt as u64)
            || entry["bytes_per_pixel"].as_u64() != Some(fmt.bytes_per_pixel() as u64)
            || entry["color"].as_bool() != Some(fmt.is_color())
        {
            return Err(format!("texture_formats.{name} divergente"));
        }
    }
    for (name, val) in [
        ("UniformBuffer", GpuBindEntryKind::UniformBuffer as u64),
        (
            "StorageBufferReadOnly",
            GpuBindEntryKind::StorageBufferReadOnly as u64,
        ),
        (
            "StorageBufferReadWrite",
            GpuBindEntryKind::StorageBufferReadWrite as u64,
        ),
        ("Texture2D", GpuBindEntryKind::Texture2D as u64),
        ("SamplerLinear", GpuBindEntryKind::SamplerLinear as u64),
    ] {
        if bl["bind_entry_kinds"][name].as_u64() != Some(val) {
            return Err(format!("bind_entry_kinds.{name} divergente"));
        }
    }
    for (name, val) in [
        ("Pos3Color3", GpuVertexLayout::Pos3Color3 as u64),
        (
            "Pos3Normal3Color3",
            GpuVertexLayout::Pos3Normal3Color3 as u64,
        ),
        ("Pos3Uv2", GpuVertexLayout::Pos3Uv2 as u64),
        ("Pos3Normal3Uv2", GpuVertexLayout::Pos3Normal3Uv2 as u64),
    ] {
        if bl["vertex_layouts"][name].as_u64() != Some(val) {
            return Err(format!("vertex_layouts.{name} divergente"));
        }
    }
    for (name, val) in [
        ("DEPTH_TEST", GPU_PIPELINE_FLAG_DEPTH_TEST as u64),
        ("CULL_BACK", GPU_PIPELINE_FLAG_CULL_BACK as u64),
        ("ALPHA_BLEND", GPU_PIPELINE_FLAG_ALPHA_BLEND as u64),
        ("LINE_LIST", GPU_PIPELINE_FLAG_LINE_LIST as u64),
    ] {
        if bl["pipeline_flags"][name].as_u64() != Some(val) {
            return Err(format!("pipeline_flags.{name} divergente"));
        }
    }
    for (name, val) in [
        ("Pending", GpuCompletionStatus::Pending as u64),
        ("Completed", GpuCompletionStatus::Completed as u64),
        ("Failed", GpuCompletionStatus::Failed as u64),
        ("Cancelled", GpuCompletionStatus::Cancelled as u64),
    ] {
        if bl["completion_statuses"][name].as_u64() != Some(val) {
            return Err(format!("completion_statuses.{name} divergente"));
        }
    }
    for (name, val) in [
        ("Pending", GpuReadStatus::Pending as u64),
        ("Ready", GpuReadStatus::Ready as u64),
        ("Failed", GpuReadStatus::Failed as u64),
    ] {
        if bl["read_statuses"][name].as_u64() != Some(val) {
            return Err(format!("read_statuses.{name} divergente"));
        }
    }
    if bl["texture_export"]["internal_copy_row_alignment_bytes"].as_u64()
        != Some(GPU_TEXTURE_COPY_ROW_ALIGNMENT as u64)
    {
        return Err("internal_copy_row_alignment_bytes divergente".into());
    }

    let lim = &spec["limits"];
    for (name, val) in [
        ("max_shader_bytes", GPU_MAX_SHADER_BYTES),
        ("max_cmd_bytes", GPU_MAX_CMD_BYTES),
        ("max_texture_dimension", GPU_MAX_TEXTURE_DIMENSION as usize),
        ("max_buffer_bytes_default", GPU_MAX_BUFFER_BYTES),
        ("max_readback_bytes", GPU_MAX_READBACK_BYTES),
        ("max_file_upload_bytes", GPU_MAX_FILE_UPLOAD_BYTES),
        ("max_bind_group_entries", GPU_MAX_BIND_GROUP_ENTRIES),
        (
            "max_bind_groups_per_pipeline",
            GPU_MAX_BIND_GROUPS_PER_PIPELINE,
        ),
        (
            "max_async_reads_per_session",
            GPU_MAX_ASYNC_READS_PER_SESSION,
        ),
        ("max_async_reads_global", GPU_MAX_ASYNC_READS_GLOBAL),
        (
            "max_async_read_bytes_per_session",
            GPU_MAX_ASYNC_READ_BYTES_PER_SESSION,
        ),
        (
            "max_async_read_bytes_global",
            GPU_MAX_ASYNC_READ_BYTES_GLOBAL,
        ),
        (
            "max_retained_tickets_per_session",
            GPU_MAX_RETAINED_TICKETS_PER_SESSION,
        ),
    ] {
        if lim[name].as_u64() != Some(val as u64) {
            return Err(format!("limits.{name} divergente"));
        }
    }

    // Comprobar que cada firma del contrato supera la validación real del host y cubre la superficie GPU de wasos_v1.
    let imports = spec["imports"].as_array().ok_or("faltan imports")?;
    let expected_names = [
        "gpu_caps",
        "gpu_create",
        "gpu_write",
        "gpu_copy",
        "gpu_submit",
        "io_submit",
        "io_poll",
        "io_cancel",
        "handle_close",
    ];
    for expected_name in expected_names {
        if !imports
            .iter()
            .any(|imp| imp["name"].as_str() == Some(expected_name))
        {
            return Err(format!("falta import GPU/IO requerido: {expected_name}"));
        }
    }
    let mut parsed_imports = Vec::with_capacity(imports.len());
    for imp in imports {
        let name = imp["name"].as_str().ok_or("nombre import inválido")?;
        let params: Vec<&str> = imp["params"]
            .as_array()
            .ok_or("params inválido")?
            .iter()
            .map(|v| v.as_str().ok_or("param no string"))
            .collect::<Result<_, _>>()?;
        let results: Vec<&str> = imp["results"]
            .as_array()
            .ok_or("results inválido")?
            .iter()
            .map(|v| v.as_str().ok_or("result no string"))
            .collect::<Result<_, _>>()?;
        parsed_imports.push((name, params, results));
    }
    let refs: Vec<(&str, Vec<&str>, Vec<&str>)> = parsed_imports;
    let sigs: Vec<(&str, &[&str], &[&str])> = refs
        .iter()
        .map(|(n, p, r)| (*n, p.as_slice(), r.as_slice()))
        .collect();
    let wasm = build_wat_for_imports(wasos_protocol::ABI_MODULE, &sigs);
    ValidatedAbiModule::parse(&wasm)
        .map_err(|e| format!("validador rechazó el contrato: {e:?}"))?;
    Ok(())
}

fn verify_published_docs_match(spec: &Value) {
    let funciones = std::fs::read_to_string(repo_root().join("sdk/FUNCIONES.md"))
        .expect("leer sdk/FUNCIONES.md");
    for imp in spec["imports"].as_array().unwrap() {
        let name = imp["name"].as_str().unwrap();
        let needle = format!("`{name}`");
        assert!(
            funciones.contains(&needle),
            "sdk/FUNCIONES.md no documenta el import vigente {needle}"
        );
    }
}

fn load_or_compile_c_guest(dir: &Path) -> Vec<u8> {
    let fixture_dir = repo_root().join("crates/wasos-app/tests/gpu/gq13");
    let src = fixture_dir.join("parity.c");
    let prebuilt = fixture_dir.join("parity_c.wasm");
    assert!(src.is_file(), "falta {}", src.display());
    if let Ok(status) = Command::new("clang")
        .args([
            "--target=wasm32",
            "-O2",
            "-nostdlib",
            "-Wl,--no-entry",
            "-Wl,--export-memory",
            "-Wl,--export=wasos_init",
            "-Wl,--export=wasos_frame",
            "-Wl,--allow-undefined",
            "-o",
        ])
        .arg(dir.join("parity_c.wasm"))
        .arg(&src)
        .status()
    {
        assert!(status.success(), "clang falló compilando parity.c");
        return std::fs::read(dir.join("parity_c.wasm")).unwrap();
    }
    let bytes = std::fs::read(&prebuilt)
        .unwrap_or_else(|e| panic!("ni clang ni {} disponibles: {e}", prebuilt.display()));
    ValidatedAbiModule::parse(&bytes).expect("parity_c.wasm inválido");
    bytes
}

const RUST_PARITY_SRC: &str = r#"
#![no_std]
use core::panic::PanicInfo;
use wasos_sdk::gpu::{self, BindGroupEntry, BindEntryKind, BufferUsage};
use wasos_sdk::{CqEntry, IoOp, io};

#[panic_handler]
fn panic(_: &PanicInfo) -> ! { core::arch::wasm32::unreachable() }

static WGSL_INC: &str = "@group(0) @binding(0) var<storage, read_write> v: array<u32>;\n@compute @workgroup_size(1) fn main() { v[0] = v[0] + 1u; }\n";

static mut CAPS: [u8; 136] = [0; 136];
#[repr(C, align(4))]
struct AlignedOut([u8; 256]);
static mut OUT: AlignedOut = AlignedOut([0; 256]);
static mut CMD: [u8; 32] = [0; 32];
static mut BUF: i32 = 0;
static mut TEX: i32 = 0;
static mut DEPTH: i32 = 0;
static mut RID_BUF: u64 = 0;
static mut RID_TEX: u64 = 0;
static mut BUF_DONE: bool = false;
static mut TEX_DONE: bool = false;
static mut PHASE: i32 = 0;
static mut AFTER_INC: u32 = 0;
static mut AFTER_WRITE: u32 = 0;
static mut BUF_READ: [u8; 4] = [0; 4];
static mut TMP_READ: [u8; 4] = [0; 4];
static mut CROP: [u8; 24] = [0; 24];
static mut ERRS: [i32; 6] = [0; 6];

const EMPTY_CQ: CqEntry = CqEntry {
    req_id: 0,
    status: 0,
    flags: 0,
    value: 0,
    aux: 0,
};

fn build_inc_cmd(cp: i32, bg: i32) -> usize {
    let mut cb = gpu::CommandBuffer::new(unsafe { &mut *core::ptr::addr_of_mut!(CMD) });
    assert!(cb.begin_compute_pass());
    assert!(cb.set_compute_pipeline(cp));
    assert!(cb.set_bind_group(0, bg));
    assert!(cb.dispatch_workgroups(1, 1, 1));
    assert!(cb.end_compute_pass());
    cb.len()
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_init(_w: i32, _h: i32) {
    unsafe {
        if gpu::caps(&mut *core::ptr::addr_of_mut!(CAPS)) != 136 { core::arch::wasm32::unreachable(); }
        BUF = gpu::create_buffer(BufferUsage::Storage, 16);
        if BUF <= 0 { core::arch::wasm32::unreachable(); }
        let zero = 0u32.to_le_bytes();
        if gpu::write_buffer(BUF, 0, &zero) != 0 { core::arch::wasm32::unreachable(); }
        let entries = [BindGroupEntry::new(0, BindEntryKind::StorageBufferReadWrite, BUF)];
        let bg = gpu::create_bind_group(&entries);
        let sh = gpu::create_shader(WGSL_INC);
        let cp = gpu::create_compute_pipeline(sh, "main", &[bg]);
        let cmd_len = build_inc_cmd(cp, bg);
        let cmd = core::slice::from_raw_parts(core::ptr::addr_of!(CMD) as *const u8, cmd_len);
        if gpu::submit(cmd) != 0 { core::arch::wasm32::unreachable(); }
        if gpu::submit(cmd) != 0 { core::arch::wasm32::unreachable(); }

        let mut cq = [EMPTY_CQ; 1];
        let mut e0 = io::entry(IoOp::GpuReadBuffer);
        e0.handle = BUF as i64;
        e0.offset = 2;
        e0.out_ptr = core::ptr::addr_of_mut!(TMP_READ) as u32;
        e0.out_cap = 4;
        if io::submit(&[e0]) != 1 { core::arch::wasm32::unreachable(); }
        if io::poll(&mut cq) != 1 || cq[0].req_id != e0.req_id { core::arch::wasm32::unreachable(); }
        ERRS[0] = cq[0].status;

        ERRS[1] = gpu::read_buffer(BUF as u32, 0, core::slice::from_raw_parts_mut(core::ptr::addr_of_mut!(OUT.0) as *mut u8, 4 * 1024 * 1024 + 4));

        TEX = gpu::create_texture(4, 4, 1);
        DEPTH = gpu::create_render_target(4, 4, gpu::TextureFormat::Depth32Float);
        ERRS[2] = gpu::copy_texture(TEX, 0, 0, TEX, 0, 0, 1, 1);

        let mut e3 = io::entry(IoOp::GpuReadTexture);
        e3.handle = DEPTH as i64;
        e3.arg0 = 0;
        e3.arg1 = 1u64 | (1u64 << 32);
        e3.out_ptr = core::ptr::addr_of_mut!(TMP_READ) as u32;
        e3.out_cap = 4;
        if io::submit(&[e3]) != 1 { core::arch::wasm32::unreachable(); }
        if io::poll(&mut cq) != 1 || cq[0].req_id != e3.req_id { core::arch::wasm32::unreachable(); }
        ERRS[3] = cq[0].status;

        for y in 0..2u32 {
            for x in 0..3u32 {
                let idx = ((y * 3 + x) * 4) as usize;
                CROP[idx + 0] = (15 + x * 80 + y * 5) as u8;
                CROP[idx + 1] = (40 + y * 120 + x * 11) as u8;
                CROP[idx + 2] = (90 + x * 33 + y * 27) as u8;
                CROP[idx + 3] = (0x44 + y * 0x55 + x * 0x11) as u8;
            }
        }
        if gpu::write_texture_region(TEX, 1, 1, 3, 2, 12, &*core::ptr::addr_of!(CROP)) != 0 {
            core::arch::wasm32::unreachable();
        }

        let mut e_cancel = io::entry(IoOp::GpuReadBuffer);
        e_cancel.handle = BUF as i64;
        e_cancel.offset = 0;
        e_cancel.out_ptr = core::ptr::addr_of_mut!(TMP_READ) as u32;
        e_cancel.out_cap = 4;
        if io::submit(&[e_cancel]) != 1 { core::arch::wasm32::unreachable(); }
        if io::cancel(e_cancel.req_id) != 0 { core::arch::wasm32::unreachable(); }
        ERRS[5] = io::cancel(e_cancel.req_id);
        if io::poll(&mut cq) != 1 || cq[0].req_id != e_cancel.req_id { core::arch::wasm32::unreachable(); }
        ERRS[4] = cq[0].status;

        CROP = [0; 24];
        let mut e_buf = io::entry(IoOp::GpuReadBuffer);
        e_buf.handle = BUF as i64;
        e_buf.offset = 0;
        e_buf.out_ptr = core::ptr::addr_of_mut!(BUF_READ) as u32;
        e_buf.out_cap = 4;
        RID_BUF = e_buf.req_id;

        let mut e_tex = io::entry(IoOp::GpuReadTexture);
        e_tex.handle = TEX as i64;
        e_tex.arg0 = 1u64 | (1u64 << 32);
        e_tex.arg1 = 3u64 | (2u64 << 32);
        e_tex.out_ptr = core::ptr::addr_of_mut!(CROP) as u32;
        e_tex.out_cap = 24;
        RID_TEX = e_tex.req_id;

        if io::submit(&[e_buf, e_tex]) != 2 { core::arch::wasm32::unreachable(); }
        BUF_DONE = false;
        TEX_DONE = false;
        PHASE = 0;
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_frame(_t: i32) {
    unsafe {
        let mut cqs = [EMPTY_CQ; 4];
        if PHASE == 0 {
            let n = io::poll(&mut cqs);
            if n < 0 { core::arch::wasm32::unreachable(); }
            for i in 0..(n as usize) {
                let c = cqs[i];
                if c.req_id == RID_BUF {
                    if c.status != 0 || c.value != 4 { core::arch::wasm32::unreachable(); }
                    BUF_DONE = true;
                } else if c.req_id == RID_TEX {
                    if c.status != 0 || c.value != 24 { core::arch::wasm32::unreachable(); }
                    TEX_DONE = true;
                }
            }
            if BUF_DONE && TEX_DONE {
                AFTER_INC = u32::from_le_bytes(BUF_READ);
                let ten = 10u32.to_le_bytes();
                if gpu::write_buffer(BUF, 0, &ten) != 0 { core::arch::wasm32::unreachable(); }
                let mut e_buf = io::entry(IoOp::GpuReadBuffer);
                e_buf.handle = BUF as i64;
                e_buf.offset = 0;
                e_buf.out_ptr = core::ptr::addr_of_mut!(BUF_READ) as u32;
                e_buf.out_cap = 4;
                RID_BUF = e_buf.req_id;
                if io::submit(&[e_buf]) != 1 { core::arch::wasm32::unreachable(); }
                PHASE = 1;
            }
        } else if PHASE == 1 {
            let n = io::poll(&mut cqs);
            if n < 0 { core::arch::wasm32::unreachable(); }
            for i in 0..(n as usize) {
                let c = cqs[i];
                if c.req_id == RID_BUF {
                    if c.status != 0 || c.value != 4 { core::arch::wasm32::unreachable(); }
                    AFTER_WRITE = u32::from_le_bytes(BUF_READ);
                    if io::handle_close(DEPTH as i64) != 0 { core::arch::wasm32::unreachable(); }
                    OUT.0[..128].copy_from_slice(core::slice::from_raw_parts(core::ptr::addr_of!(CAPS) as *const u8, 128));
                    OUT.0[128..136].fill(0);
                    OUT.0[136..140].copy_from_slice(&AFTER_INC.to_le_bytes());
                    OUT.0[140..144].copy_from_slice(&AFTER_WRITE.to_le_bytes());
                    for j in 0..6 {
                        OUT.0[144 + j * 4..148 + j * 4].copy_from_slice(&ERRS[j].to_le_bytes());
                    }
                    OUT.0[168..192].copy_from_slice(&*core::ptr::addr_of!(CROP));
                    OUT.0[252] = 0xAB;
                    PHASE = 2;
                }
            }
        }
        let words = core::slice::from_raw_parts(core::ptr::addr_of!(OUT.0) as *const u32, 64);
        wasos_sdk::surface_present(words, 64, 1);
    }
}
"#;

fn compile_rust_guest(dir: &Path) -> Vec<u8> {
    let abi_src = repo_root().join("crates/wasos-abi/src/lib.rs");
    let abi_rlib = dir.join("libwasos_abi.rlib");
    let st_abi = Command::new("rustc")
        .args([
            "--edition=2024",
            "--target",
            "wasm32-unknown-unknown",
            "--crate-type",
            "rlib",
            "--crate-name",
            "wasos_abi",
            "-C",
            "opt-level=s",
            "-o",
        ])
        .arg(&abi_rlib)
        .arg(&abi_src)
        .status()
        .expect("compilar wasos-abi");
    assert!(st_abi.success(), "rustc falló compilando wasos-abi");

    let sdk_src = repo_root().join("sdk/wasos-sdk/src/lib.rs");
    let rlib = dir.join("libwasos_sdk.rlib");
    let st_sdk = Command::new("rustc")
        .args([
            "--edition=2024",
            "--target",
            "wasm32-unknown-unknown",
            "--crate-type",
            "rlib",
            "--crate-name",
            "wasos_sdk",
            "-C",
            "opt-level=s",
            "--extern",
        ])
        .arg(format!("wasos_abi={}", abi_rlib.display()))
        .arg("-o")
        .arg(&rlib)
        .arg(&sdk_src)
        .status()
        .expect("compilar wasos-sdk");
    assert!(st_sdk.success(), "rustc falló compilando wasos-sdk");

    let src = dir.join("parity.rs");
    let out = dir.join("parity_rs.wasm");
    std::fs::write(&src, RUST_PARITY_SRC).unwrap();
    let st = Command::new("rustc")
        .args([
            "--edition=2024",
            "--target",
            "wasm32-unknown-unknown",
            "--crate-type",
            "cdylib",
            "-C",
            "opt-level=s",
            "-C",
            "panic=abort",
            "-L",
        ])
        .arg(format!("dependency={}", dir.display()))
        .arg("--extern")
        .arg(format!("wasos_sdk={}", rlib.display()))
        .arg("-o")
        .arg(&out)
        .arg(&src)
        .status()
        .expect("compilar parity.rs");
    assert!(st.success(), "rustc falló compilando parity.rs");
    std::fs::read(out).unwrap()
}

fn run_parity_guest(host: &wasos_app::Host, tag: &str, wasm: &[u8]) -> Vec<u8> {
    let tab = host.open_tab(VerifiedOrigin::local(tag).unwrap()).unwrap();
    let s = host.tab_session(tab).unwrap();
    let surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 64, 1).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();
    let app = host.spawn_abi_app(s, wasm, 64, 1).unwrap();
    let mut final_buf = None;
    for i in 0..200 {
        let rep = host
            .step_interactive_session(s, app, surf, 16, 16 + i * 16)
            .unwrap();
        if let Some((_, _, px)) = rep.presented
            && px.len() >= 256
            && px[252] == 0xAB
        {
            final_buf = Some(px);
            break;
        }
    }
    host.close_gpu_session(s);
    host.destroy_abi_app(s, app).unwrap();
    host.close_tab(tab).unwrap();
    final_buf.unwrap_or_else(|| panic!("{tag} no completó la secuencia de paridad"))
}

#[test]
fn gq13_c_rust_parity() {
    let spec = load_contract();
    verify_contract_spec(&spec).expect("docs/abi/wasos_v1_gpu.json no coincide con el contrato");
    verify_published_docs_match(&spec);

    let dir = std::env::temp_dir().join(format!("wasos-gq13-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let wasm_c = load_or_compile_c_guest(&dir);
    let wasm_rs = compile_rust_guest(&dir);

    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.is_gpu_process());
    let out_c = run_parity_guest(&host, "gq13-c", &wasm_c);
    let out_rs = run_parity_guest(&host, "gq13-rs", &wasm_rs);
    host.shutdown();
    let _ = std::fs::remove_dir_all(&dir);

    assert_eq!(out_c, out_rs, "paridad byte a byte C sin SDK vs Rust");
    assert_eq!(u32::from_le_bytes(out_c[136..140].try_into().unwrap()), 2);
    assert_eq!(u32::from_le_bytes(out_c[140..144].try_into().unwrap()), 10);
    let expected_errs = [-1i32, -4, -1, -1, -6, -3];
    for (i, exp) in expected_errs.iter().enumerate() {
        let got = i32::from_le_bytes(out_c[144 + i * 4..148 + i * 4].try_into().unwrap());
        assert_eq!(got, *exp, "error de contrato #{i}");
    }
    // Comprobar píxeles RGBA exportados (3x2 impar con alfa distinto).
    let mut expected_crop = [0u8; 24];
    for y in 0..2u32 {
        for x in 0..3u32 {
            let idx = ((y * 3 + x) * 4) as usize;
            expected_crop[idx] = (15 + x * 80 + y * 5) as u8;
            expected_crop[idx + 1] = (40 + y * 120 + x * 11) as u8;
            expected_crop[idx + 2] = (90 + x * 33 + y * 27) as u8;
            expected_crop[idx + 3] = (0x44 + y * 0x55 + x * 0x11) as u8;
        }
    }
    assert_eq!(&out_c[168..192], &expected_crop);
}

#[test]
fn gq13_contract_drift_attack() {
    let spec = load_contract();
    let limits = AbiLimits::default();

    // 1. Firma divergente en imports GPU debe rechazarse antes de ejecutar.
    let bad_ret = build_wat_for_imports(
        wasos_protocol::ABI_MODULE,
        &[(
            "gpu_create",
            &["i32", "i32", "i32"],
            &["i32"], // debe ser i64
        )],
    );
    assert!(ValidatedAbiModule::parse(&bad_ret).is_err());
    let diag = diagnose_abi_module(&bad_ret, &limits).expect_err("diagnóstico esperado");
    assert!(
        diag.contains("gpu_create"),
        "diagnóstico inesperado: {diag}"
    );

    let bad_arity = build_wat_for_imports(
        wasos_protocol::ABI_MODULE,
        &[(
            "gpu_copy",
            &["i64", "i64", "i32"], // falta 1 param
            &["i32"],
        )],
    );
    assert!(ValidatedAbiModule::parse(&bad_arity).is_err());
    let diag = diagnose_abi_module(&bad_arity, &limits).expect_err("diagnóstico esperado");
    assert!(diag.contains("gpu_copy"), "diagnóstico inesperado: {diag}");

    // 2. Módulos/versiones retiradas declaradas en la especificación deben rechazarse antes de ejecutar.
    for retired in spec["retired_modules"].as_array().unwrap() {
        let mod_name = retired.as_str().unwrap();
        let wasm = build_wat_for_imports(mod_name, &[("gpu_caps", &["i32", "i32"], &["i32"])]);
        assert!(
            ValidatedAbiModule::parse(&wasm).is_err(),
            "módulo retirado {mod_name} no fue rechazado"
        );
    }

    // 3. Versiones de lote de comandos retiradas deben rechazarse antes de ejecutar.
    for retired_ver in spec["retired_batch_versions"].as_array().unwrap() {
        let ver = retired_ver.as_u64().unwrap() as u8;
        let bad_batch = [ver, 1, 0, 13];
        assert_eq!(
            validate_gpu_batch(&bad_batch),
            Err(GpuError::MalformedCommandStream),
            "versión de lote retirada {ver:#x} no fue rechazada"
        );
    }

    // 4. El verificador de la especificación detecta deriva sin enlazar un segundo protocolo.
    let mut drifted_sig = spec.clone();
    drifted_sig["imports"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|i| i["name"].as_str() == Some("gpu_create"))
        .unwrap()["results"] = serde_json::json!(["i32"]);
    assert!(verify_contract_spec(&drifted_sig).is_err());

    let mut drifted_ver = spec.clone();
    drifted_ver["binary_layout"]["gpu_batch_version"] = serde_json::json!(129);
    assert!(verify_contract_spec(&drifted_ver).is_err());

    let mut drifted_caps = spec.clone();
    drifted_caps["binary_layout"]["gpu_effective_caps_bytes"] = serde_json::json!(132);
    assert!(verify_contract_spec(&drifted_caps).is_err());
}
