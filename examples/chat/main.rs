#![no_std]

use core::cell::UnsafeCell;
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}

#[link(wasm_import_module = "wasos_v0")]
unsafe extern "C" {
    fn surface_present(ptr: i32, width: i32, height: i32) -> i32;
    fn input_poll(out_ptr: i32) -> i32;
    fn log(ptr: i32, len: i32) -> i32;
    fn fs_pick_open(rights: i32) -> i64;
    fn fs_pick_poll() -> i64;
    fn fs_read(handle: i64, offset: i64, out_ptr: i32, out_cap: i32) -> i32;
    fn fs_close(handle: i64) -> i32;
    fn gpu_create_buffer(usage: i32, size: i32) -> i32;
    fn gpu_write_buffer(handle: i32, offset: i32, ptr: i32, len: i32) -> i32;
    fn gpu_upload_from_file(
        file_handle: i64,
        file_offset: i64,
        gpu_buffer: i32,
        gpu_offset: i32,
        len: i32,
    ) -> i32;
    fn gpu_read_buffer(handle: i32, offset: i32, out_ptr: i32, len: i32) -> i32;
    fn gpu_create_bind_group(entries_ptr: i32, entry_count: i32) -> i32;
    fn gpu_create_shader(ptr: i32, len: i32) -> i32;
    fn gpu_create_compute_pipeline(
        shader: i32,
        entry_ptr: i32,
        entry_len: i32,
        bind_groups_ptr: i32,
        bind_group_count: i32,
    ) -> i32;
    fn gpu_submit(ptr: i32, len: i32) -> i32;
    fn gpu_destroy(handle: i32) -> i32;
}

const FB_W: usize = 1024;
const FB_H: usize = 768;
const CHAR_W: usize = 8;
const INPUT_EV_BYTES: usize = 16;

const EV_KEY_DOWN: i32 = 1;
const EV_MOUSE_DOWN: i32 = 4;
const EV_TEXT: i32 = 6;
const EV_RESIZE: i32 = 8;

const KEY_BACKSPACE: u32 = 8;
const KEY_ENTER: u32 = 13;
const KEY_O: u32 = b'o' as u32;

const FS_RIGHT_READ: i32 = 0;
const FS_ABI_PENDING: i64 = 0;

// GPU ABI constants (wasos-protocol/src/gpu.rs)
const GPU_USAGE_STORAGE: i32 = 4;
const BG_STORAGE_RO: i32 = 2;
const BG_STORAGE_RW: i32 = 3;
const GPU_BATCH_VERSION: u8 = 0x82;
const OP_SET_BIND_GROUP: u8 = 12;
const OP_BEGIN_COMPUTE_PASS: u8 = 13;
const OP_SET_COMPUTE_PIPELINE: u8 = 14;
const OP_DISPATCH_WORKGROUPS: u8 = 15;
const OP_END_COMPUTE_PASS: u8 = 16;
const GPU_MAX_UPLOAD_BYTES: usize = 16 * 1024 * 1024;

// GGUF v3 constants
const GGUF_MAGIC: &[u8; 4] = b"GGUF";
const GGUF_TYPE_UINT8: u32 = 0;
const GGUF_TYPE_INT8: u32 = 1;
const GGUF_TYPE_UINT16: u32 = 2;
const GGUF_TYPE_INT16: u32 = 3;
const GGUF_TYPE_UINT32: u32 = 4;
const GGUF_TYPE_INT32: u32 = 5;
const GGUF_TYPE_FLOAT32: u32 = 6;
const GGUF_TYPE_BOOL: u32 = 7;
const GGUF_TYPE_STRING: u32 = 8;
const GGUF_TYPE_ARRAY: u32 = 9;
const GGUF_TYPE_UINT64: u32 = 10;
const GGUF_TYPE_INT64: u32 = 11;
const GGUF_TYPE_FLOAT64: u32 = 12;
const GGML_TYPE_F32: u32 = 0;

const HEADER_CAP: usize = 16 * 1024;
const MAX_VOCAB: usize = 64;
const MAX_DIM: usize = 64;
const MAX_TOKEN_LEN: usize = 32;
const MAX_NAME_LEN: usize = 48;
const MAX_PROMPT_LEN: usize = 128;
const MAX_HISTORY: usize = 8;
const MAX_LINE_LEN: usize = 64;

const WGSL_MATVEC_ARGMAX: &str = r#"
@group(0) @binding(0) var<storage, read> weights: array<f32>;
@group(0) @binding(1) var<storage, read> input_data: array<u32>;
@group(0) @binding(2) var<storage, read_write> out_data: array<u32>;

@compute @workgroup_size(1)
fn cs_main(@builtin(global_invocation_id) gid: vec3u) {
    if (gid.x != 0u) {
        return;
    }
    let vocab_size = input_data[0];
    let dim = input_data[1];
    var best_idx: u32 = 0u;
    var best_score: f32 = -3.402823e38;
    for (var v: u32 = 0u; v < vocab_size; v = v + 1u) {
        var acc: f32 = 0.0;
        let row = v * dim;
        for (var d: u32 = 0u; d < dim; d = d + 1u) {
            let x = bitcast<f32>(input_data[4u + d]);
            acc = acc + weights[row + d] * x;
        }
        if (v == 0u || acc > best_score) {
            best_score = acc;
            best_idx = v;
        }
    }
    out_data[0] = best_idx;
    out_data[1] = bitcast<u32>(best_score);
}
"#;

const ENTRY_MAIN: &[u8] = b"cs_main";

#[repr(transparent)]
struct Cell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Cell<T> {}

static FB: Cell<[u32; FB_W * FB_H]> = Cell(UnsafeCell::new([0; FB_W * FB_H]));
static HEADER_BUF: Cell<[u8; HEADER_CAP]> = Cell(UnsafeCell::new([0; HEADER_CAP]));
static EV_BUF: Cell<[u8; INPUT_EV_BYTES]> = Cell(UnsafeCell::new([0; INPUT_EV_BYTES]));
static LOG_BUF: Cell<[u8; 160]> = Cell(UnsafeCell::new([0; 160]));
static INPUT_WORDS: Cell<[u32; 4 + MAX_DIM]> = Cell(UnsafeCell::new([0; 4 + MAX_DIM]));
static OUT_WORDS: Cell<[u32; 4]> = Cell(UnsafeCell::new([0; 4]));
static CMD_BUF: Cell<[u8; 32]> = Cell(UnsafeCell::new([0; 32]));
static BG_ENTRIES: Cell<[i32; 9]> = Cell(UnsafeCell::new([0; 9]));
static BG_ARR: Cell<[i32; 1]> = Cell(UnsafeCell::new([0; 1]));

#[derive(Clone, Copy)]
struct TokenEntry {
    bytes: [u8; MAX_TOKEN_LEN],
    len: usize,
}

impl TokenEntry {
    const fn empty() -> Self {
        Self {
            bytes: [0; MAX_TOKEN_LEN],
            len: 0,
        }
    }
}

#[derive(Clone, Copy)]
struct HistoryLine {
    is_user: bool,
    bytes: [u8; MAX_LINE_LEN],
    len: usize,
}

impl HistoryLine {
    const fn empty() -> Self {
        Self {
            is_user: false,
            bytes: [0; MAX_LINE_LEN],
            len: 0,
        }
    }
}

struct ChatState {
    w: usize,
    h: usize,
    model_loaded: bool,
    pick_pending: bool,
    fs_handle: i64,
    weights_buf: i32,
    input_buf: i32,
    out_buf: i32,
    bind_group: i32,
    shader: i32,
    pipeline: i32,
    vocab_size: usize,
    dim: usize,
    model_name: [u8; MAX_NAME_LEN],
    model_name_len: usize,
    tokens: [TokenEntry; MAX_VOCAB],
    token_count: usize,
    prompt: [u8; MAX_PROMPT_LEN],
    prompt_len: usize,
    history: [HistoryLine; MAX_HISTORY],
    history_len: usize,
    status: u8, // 0=idle, 1=loading, 2=ready, 3=err_gguf, 4=err_gpu, 5=err_fs
    dirty: bool,
}

static STATE: Cell<ChatState> = Cell(UnsafeCell::new(ChatState {
    w: FB_W,
    h: FB_H,
    model_loaded: false,
    pick_pending: false,
    fs_handle: 0,
    weights_buf: 0,
    input_buf: 0,
    out_buf: 0,
    bind_group: 0,
    shader: 0,
    pipeline: 0,
    vocab_size: 0,
    dim: 0,
    model_name: [0; MAX_NAME_LEN],
    model_name_len: 0,
    tokens: [TokenEntry::empty(); MAX_VOCAB],
    token_count: 0,
    prompt: [0; MAX_PROMPT_LEN],
    prompt_len: 0,
    history: [HistoryLine::empty(); MAX_HISTORY],
    history_len: 0,
    status: 0,
    dirty: true,
}));

fn emit_log(prefix: &[u8], body: &[u8]) {
    let buf = unsafe { &mut *LOG_BUF.0.get() };
    let mut n = 0usize;
    let p_len = prefix.len().min(buf.len());
    buf[..p_len].copy_from_slice(&prefix[..p_len]);
    n += p_len;
    let b_len = body.len().min(buf.len() - n);
    buf[n..n + b_len].copy_from_slice(&body[..b_len]);
    n += b_len;
    unsafe {
        let _ = log(buf.as_ptr() as i32, n as i32);
    }
}

fn read_u32_le(data: &[u8], off: usize) -> Option<u32> {
    let s = data.get(off..off.checked_add(4)?)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_u64_le(data: &[u8], off: usize) -> Option<u64> {
    let s = data.get(off..off.checked_add(8)?)?;
    Some(u64::from_le_bytes([
        s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
    ]))
}

fn read_str<'a>(data: &'a [u8], off: &mut usize) -> Option<&'a [u8]> {
    let len = read_u64_le(data, *off)? as usize;
    let start = (*off).checked_add(8)?;
    let end = start.checked_add(len)?;
    let slice = data.get(start..end)?;
    *off = end;
    Some(slice)
}

fn scalar_size(ty: u32) -> Option<usize> {
    match ty {
        GGUF_TYPE_UINT8 | GGUF_TYPE_INT8 | GGUF_TYPE_BOOL => Some(1),
        GGUF_TYPE_UINT16 | GGUF_TYPE_INT16 => Some(2),
        GGUF_TYPE_UINT32 | GGUF_TYPE_INT32 | GGUF_TYPE_FLOAT32 => Some(4),
        GGUF_TYPE_UINT64 | GGUF_TYPE_INT64 | GGUF_TYPE_FLOAT64 => Some(8),
        _ => None,
    }
}

fn skip_value(data: &[u8], off: &mut usize, ty: u32) -> Option<()> {
    if let Some(sz) = scalar_size(ty) {
        let next = (*off).checked_add(sz)?;
        if next > data.len() {
            return None;
        }
        *off = next;
        return Some(());
    }
    match ty {
        GGUF_TYPE_STRING => {
            let _ = read_str(data, off)?;
            Some(())
        }
        GGUF_TYPE_ARRAY => {
            let elem_ty = read_u32_le(data, *off)?;
            *off = (*off).checked_add(4)?;
            let count = read_u64_le(data, *off)? as usize;
            *off = (*off).checked_add(8)?;
            if let Some(sz) = scalar_size(elem_ty) {
                let bytes = count.checked_mul(sz)?;
                let next = (*off).checked_add(bytes)?;
                if next > data.len() {
                    return None;
                }
                *off = next;
            } else {
                for _ in 0..count {
                    skip_value(data, off, elem_ty)?;
                }
            }
            Some(())
        }
        _ => None,
    }
}

fn align_up(v: usize, align: usize) -> Option<usize> {
    if align == 0 || !align.is_power_of_two() {
        return None;
    }
    let mask = align - 1;
    v.checked_add(mask).map(|x| x & !mask)
}

struct ParsedGguf {
    weight_file_offset: usize,
    weight_bytes: usize,
    vocab_size: usize,
    dim: usize,
}

fn parse_gguf_header(data: &[u8], st: &mut ChatState) -> Option<ParsedGguf> {
    if data.len() < 24 || &data[0..4] != GGUF_MAGIC {
        return None;
    }
    let version = read_u32_le(data, 4)?;
    if version != 3 {
        return None;
    }
    let tensor_count = read_u64_le(data, 8)? as usize;
    let kv_count = read_u64_le(data, 16)? as usize;
    if tensor_count == 0 || kv_count > 1024 || tensor_count > 1024 {
        return None;
    }

    let mut off = 24usize;
    let mut alignment: usize = 32;
    let mut vocab_size: usize = 0;
    let mut dim: usize = 0;
    st.model_name_len = 0;
    st.token_count = 0;

    for _ in 0..kv_count {
        let key = read_str(data, &mut off)?;
        let val_ty = read_u32_le(data, off)?;
        off = off.checked_add(4)?;
        if key == b"general.name" && val_ty == GGUF_TYPE_STRING {
            let s = read_str(data, &mut off)?;
            let n = s.len().min(MAX_NAME_LEN);
            st.model_name[..n].copy_from_slice(&s[..n]);
            st.model_name_len = n;
        } else if key == b"llama.vocab_size" && val_ty == GGUF_TYPE_UINT32 {
            vocab_size = read_u32_le(data, off)? as usize;
            off = off.checked_add(4)?;
        } else if key == b"llama.embedding_length" && val_ty == GGUF_TYPE_UINT32 {
            dim = read_u32_le(data, off)? as usize;
            off = off.checked_add(4)?;
        } else if key == b"general.alignment" && val_ty == GGUF_TYPE_UINT32 {
            let a = read_u32_le(data, off)? as usize;
            off = off.checked_add(4)?;
            if a.is_power_of_two() && a >= 4 {
                alignment = a;
            }
        } else if key == b"tokenizer.ggml.tokens" && val_ty == GGUF_TYPE_ARRAY {
            let elem_ty = read_u32_le(data, off)?;
            off = off.checked_add(4)?;
            let count = read_u64_le(data, off)? as usize;
            off = off.checked_add(8)?;
            if elem_ty != GGUF_TYPE_STRING {
                return None;
            }
            let mut stored = 0usize;
            for _ in 0..count {
                let s = read_str(data, &mut off)?;
                if stored < MAX_VOCAB {
                    let n = s.len().min(MAX_TOKEN_LEN);
                    st.tokens[stored].bytes[..n].copy_from_slice(&s[..n]);
                    st.tokens[stored].len = n;
                    stored += 1;
                }
            }
            st.token_count = stored;
        } else {
            skip_value(data, &mut off, val_ty)?;
        }
    }

    if vocab_size == 0 || vocab_size > MAX_VOCAB || dim == 0 || dim > MAX_DIM {
        return None;
    }

    let mut chosen_rel_off: Option<usize> = None;
    let mut fallback_rel_off: Option<usize> = None;
    for _ in 0..tensor_count {
        let name = read_str(data, &mut off)?;
        let n_dims = read_u32_le(data, off)? as usize;
        off = off.checked_add(4)?;
        if n_dims > 8 {
            return None;
        }
        let dims_bytes = n_dims.checked_mul(8)?;
        off = off.checked_add(dims_bytes)?;
        let ggml_type = read_u32_le(data, off)?;
        off = off.checked_add(4)?;
        let rel_offset = read_u64_le(data, off)? as usize;
        off = off.checked_add(8)?;

        if ggml_type == GGML_TYPE_F32 {
            if fallback_rel_off.is_none() {
                fallback_rel_off = Some(rel_offset);
            }
            if name == b"output.weight" {
                chosen_rel_off = Some(rel_offset);
            }
        }
    }

    let rel_off = chosen_rel_off.or(fallback_rel_off)?;
    let data_base = align_up(off, alignment)?;
    let weight_file_offset = data_base.checked_add(rel_off)?;
    let weight_bytes = vocab_size.checked_mul(dim)?.checked_mul(4)?;
    if weight_bytes == 0 || weight_bytes > GPU_MAX_UPLOAD_BYTES {
        return None;
    }

    Some(ParsedGguf {
        weight_file_offset,
        weight_bytes,
        vocab_size,
        dim,
    })
}

fn release_gpu(st: &mut ChatState) {
    unsafe {
        if st.pipeline > 0 {
            let _ = gpu_destroy(st.pipeline);
            st.pipeline = 0;
        }
        if st.shader > 0 {
            let _ = gpu_destroy(st.shader);
            st.shader = 0;
        }
        if st.bind_group > 0 {
            let _ = gpu_destroy(st.bind_group);
            st.bind_group = 0;
        }
        if st.out_buf > 0 {
            let _ = gpu_destroy(st.out_buf);
            st.out_buf = 0;
        }
        if st.input_buf > 0 {
            let _ = gpu_destroy(st.input_buf);
            st.input_buf = 0;
        }
        if st.weights_buf > 0 {
            let _ = gpu_destroy(st.weights_buf);
            st.weights_buf = 0;
        }
        if st.fs_handle > 0 {
            let _ = fs_close(st.fs_handle);
            st.fs_handle = 0;
        }
    }
    st.model_loaded = false;
}

fn load_model_from_handle(st: &mut ChatState, fh: i64) {
    release_gpu(st);
    st.fs_handle = fh;
    st.status = 1;

    let hdr = unsafe { &mut *HEADER_BUF.0.get() };
    let n = unsafe { fs_read(fh, 0, hdr.as_mut_ptr() as i32, HEADER_CAP as i32) };
    if n <= 0 {
        st.status = 5;
        release_gpu(st);
        emit_log(b"CHAT_ERR:", b"fs_read");
        st.dirty = true;
        return;
    }

    let parsed = match parse_gguf_header(&hdr[..n as usize], st) {
        Some(p) => p,
        None => {
            st.status = 3;
            release_gpu(st);
            emit_log(b"CHAT_ERR:", b"gguf_parse");
            st.dirty = true;
            return;
        }
    };

    let io_bytes = ((4 + MAX_DIM) * 4) as i32;
    let weights_buf = unsafe { gpu_create_buffer(GPU_USAGE_STORAGE, parsed.weight_bytes as i32) };
    let input_buf = unsafe { gpu_create_buffer(GPU_USAGE_STORAGE, io_bytes) };
    let out_buf = unsafe { gpu_create_buffer(GPU_USAGE_STORAGE, 16) };
    if weights_buf <= 0 || input_buf <= 0 || out_buf <= 0 {
        st.weights_buf = weights_buf.max(0);
        st.input_buf = input_buf.max(0);
        st.out_buf = out_buf.max(0);
        st.status = 4;
        release_gpu(st);
        emit_log(b"CHAT_ERR:", b"gpu_create_buffer");
        st.dirty = true;
        return;
    }
    st.weights_buf = weights_buf;
    st.input_buf = input_buf;
    st.out_buf = out_buf;

    // Upload weight tensor directly from FileHandle to GPU VRAM (CMP02).
    // Model weights never pass through wasm32 linear memory.
    let rc = unsafe {
        gpu_upload_from_file(
            fh,
            parsed.weight_file_offset as i64,
            weights_buf,
            0,
            parsed.weight_bytes as i32,
        )
    };
    if rc != 0 {
        st.status = 4;
        release_gpu(st);
        emit_log(b"CHAT_ERR:", b"gpu_upload_from_file");
        st.dirty = true;
        return;
    }

    let entries = unsafe { &mut *BG_ENTRIES.0.get() };
    entries[0] = 0;
    entries[1] = BG_STORAGE_RO;
    entries[2] = weights_buf;
    entries[3] = 1;
    entries[4] = BG_STORAGE_RO;
    entries[5] = input_buf;
    entries[6] = 2;
    entries[7] = BG_STORAGE_RW;
    entries[8] = out_buf;
    let bg = unsafe { gpu_create_bind_group(entries.as_ptr() as i32, 3) };
    if bg <= 0 {
        st.status = 4;
        release_gpu(st);
        emit_log(b"CHAT_ERR:", b"gpu_create_bind_group");
        st.dirty = true;
        return;
    }
    st.bind_group = bg;

    let sh_bytes = WGSL_MATVEC_ARGMAX.as_bytes();
    let sh = unsafe { gpu_create_shader(sh_bytes.as_ptr() as i32, sh_bytes.len() as i32) };
    if sh <= 0 {
        st.status = 4;
        release_gpu(st);
        emit_log(b"CHAT_ERR:", b"gpu_create_shader");
        st.dirty = true;
        return;
    }
    st.shader = sh;

    let bg_arr = unsafe { &mut *BG_ARR.0.get() };
    bg_arr[0] = bg;
    let cp = unsafe {
        gpu_create_compute_pipeline(
            sh,
            ENTRY_MAIN.as_ptr() as i32,
            ENTRY_MAIN.len() as i32,
            bg_arr.as_ptr() as i32,
            1,
        )
    };
    if cp <= 0 {
        st.status = 4;
        release_gpu(st);
        emit_log(b"CHAT_ERR:", b"gpu_create_compute_pipeline");
        st.dirty = true;
        return;
    }
    st.pipeline = cp;
    st.vocab_size = parsed.vocab_size;
    st.dim = parsed.dim;
    st.model_loaded = true;
    st.status = 2;
    st.dirty = true;

    let name_len = st.model_name_len;
    emit_log(b"CHAT_MODEL_OK:", &st.model_name[..name_len]);
}

fn push_history(st: &mut ChatState, is_user: bool, msg: &[u8]) {
    if st.history_len == MAX_HISTORY {
        for i in 1..MAX_HISTORY {
            st.history[i - 1] = st.history[i];
        }
        st.history_len = MAX_HISTORY - 1;
    }
    let idx = st.history_len;
    st.history[idx].is_user = is_user;
    let n = msg.len().min(MAX_LINE_LEN);
    st.history[idx].bytes[..n].copy_from_slice(&msg[..n]);
    st.history[idx].len = n;
    st.history_len += 1;
}

fn run_inference(st: &mut ChatState) {
    if !st.model_loaded || st.prompt_len == 0 {
        return;
    }
    let prompt_len = st.prompt_len;
    let mut prompt_copy = [0u8; MAX_PROMPT_LEN];
    prompt_copy[..prompt_len].copy_from_slice(&st.prompt[..prompt_len]);
    push_history(st, true, &prompt_copy[..prompt_len]);
    st.prompt_len = 0;

    // Encode prompt deterministically into x[0..dim]:
    // lane i = (b as usize) % dim accumulates (b as f32) / 255.0
    let mut x = [0.0f32; MAX_DIM];
    for &b in &prompt_copy[..prompt_len] {
        let lane = (b as usize) % st.dim;
        x[lane] += (b as f32) / 255.0;
    }

    let in_words = unsafe { &mut *INPUT_WORDS.0.get() };
    in_words[0] = st.vocab_size as u32;
    in_words[1] = st.dim as u32;
    in_words[2] = 0;
    in_words[3] = 0;
    for d in 0..st.dim {
        in_words[4 + d] = x[d].to_bits();
    }
    let write_bytes = ((4 + st.dim) * 4) as i32;
    if unsafe { gpu_write_buffer(st.input_buf, 0, in_words.as_ptr() as i32, write_bytes) } != 0 {
        st.status = 4;
        emit_log(b"CHAT_ERR:", b"gpu_write_buffer");
        st.dirty = true;
        return;
    }

    // Encode batch version 0x82, payload_len = 29, total = 32 bytes.
    let cmd = unsafe { &mut *CMD_BUF.0.get() };
    cmd[0] = GPU_BATCH_VERSION;
    cmd[1..3].copy_from_slice(&29u16.to_le_bytes());
    cmd[3] = OP_BEGIN_COMPUTE_PASS;
    cmd[4] = OP_SET_COMPUTE_PIPELINE;
    cmd[5..9].copy_from_slice(&(st.pipeline as u32).to_le_bytes());
    cmd[9] = OP_SET_BIND_GROUP;
    cmd[10..14].copy_from_slice(&0u32.to_le_bytes());
    cmd[14..18].copy_from_slice(&(st.bind_group as u32).to_le_bytes());
    cmd[18] = OP_DISPATCH_WORKGROUPS;
    cmd[19..23].copy_from_slice(&1u32.to_le_bytes());
    cmd[23..27].copy_from_slice(&1u32.to_le_bytes());
    cmd[27..31].copy_from_slice(&1u32.to_le_bytes());
    cmd[31] = OP_END_COMPUTE_PASS;

    if unsafe { gpu_submit(cmd.as_ptr() as i32, 32) } != 0 {
        st.status = 4;
        emit_log(b"CHAT_ERR:", b"gpu_submit");
        st.dirty = true;
        return;
    }

    let out_words = unsafe { &mut *OUT_WORDS.0.get() };
    if unsafe { gpu_read_buffer(st.out_buf, 0, out_words.as_mut_ptr() as i32, 8) } != 0 {
        st.status = 4;
        emit_log(b"CHAT_ERR:", b"gpu_read_buffer");
        st.dirty = true;
        return;
    }

    let tok_idx = out_words[0] as usize;
    if tok_idx < st.token_count {
        let len = st.tokens[tok_idx].len;
        let tok_bytes = st.tokens[tok_idx].bytes;
        push_history(st, false, &tok_bytes[..len]);
        emit_log(b"CHAT_REPLY:", &tok_bytes[..len]);
    } else {
        push_history(st, false, b"?");
        emit_log(b"CHAT_REPLY:", b"?");
    }
    st.dirty = true;
}

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16) | ((a as u32) << 24)
}

fn glyph_for(ch: char) -> [u8; 8] {
    match ch {
        ' ' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        '!' => [0x18, 0x18, 0x18, 0x18, 0x18, 0x00, 0x18, 0x00],
        '"' => [0x66, 0x66, 0x24, 0x00, 0x00, 0x00, 0x00, 0x00],
        '#' => [0x24, 0x7E, 0x24, 0x24, 0x7E, 0x24, 0x00, 0x00],
        '$' => [0x18, 0x3E, 0x58, 0x3C, 0x1A, 0x7C, 0x18, 0x00],
        '%' => [0x62, 0x64, 0x08, 0x10, 0x26, 0x46, 0x00, 0x00],
        '&' => [0x38, 0x44, 0x38, 0x54, 0x48, 0x48, 0x36, 0x00],
        '\'' => [0x18, 0x18, 0x30, 0x00, 0x00, 0x00, 0x00, 0x00],
        '(' => [0x0C, 0x18, 0x30, 0x30, 0x30, 0x18, 0x0C, 0x00],
        ')' => [0x30, 0x18, 0x0C, 0x0C, 0x0C, 0x18, 0x30, 0x00],
        '*' => [0x00, 0x66, 0x3C, 0xFF, 0x3C, 0x66, 0x00, 0x00],
        '+' => [0x00, 0x18, 0x18, 0x7E, 0x18, 0x18, 0x00, 0x00],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x30, 0x00],
        '-' => [0x00, 0x00, 0x00, 0x7E, 0x00, 0x00, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x00],
        '/' => [0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x00, 0x00],
        ':' => [0x00, 0x18, 0x18, 0x00, 0x18, 0x18, 0x00, 0x00],
        ';' => [0x00, 0x18, 0x18, 0x00, 0x18, 0x18, 0x30, 0x00],
        '<' => [0x0C, 0x18, 0x30, 0x60, 0x30, 0x18, 0x0C, 0x00],
        '=' => [0x00, 0x00, 0x7E, 0x00, 0x7E, 0x00, 0x00, 0x00],
        '>' => [0x30, 0x18, 0x0C, 0x06, 0x0C, 0x18, 0x30, 0x00],
        '?' => [0x3C, 0x66, 0x06, 0x0C, 0x18, 0x00, 0x18, 0x00],
        '@' => [0x3C, 0x66, 0x6E, 0x6E, 0x60, 0x62, 0x3C, 0x00],
        '[' => [0x3C, 0x30, 0x30, 0x30, 0x30, 0x30, 0x3C, 0x00],
        '\\' => [0x40, 0x20, 0x10, 0x08, 0x04, 0x02, 0x00, 0x00],
        ']' => [0x3C, 0x0C, 0x0C, 0x0C, 0x0C, 0x0C, 0x3C, 0x00],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x7E, 0x00],
        '0' => [0x3C, 0x66, 0x6E, 0x76, 0x66, 0x66, 0x3C, 0x00],
        '1' => [0x18, 0x38, 0x18, 0x18, 0x18, 0x18, 0x7E, 0x00],
        '2' => [0x3C, 0x66, 0x06, 0x1C, 0x30, 0x60, 0x7E, 0x00],
        '3' => [0x3C, 0x66, 0x06, 0x1C, 0x06, 0x66, 0x3C, 0x00],
        '4' => [0x0C, 0x1C, 0x3C, 0x6C, 0x7E, 0x0C, 0x0C, 0x00],
        '5' => [0x7E, 0x60, 0x7C, 0x06, 0x06, 0x66, 0x3C, 0x00],
        '6' => [0x3C, 0x60, 0x60, 0x7C, 0x66, 0x66, 0x3C, 0x00],
        '7' => [0x7E, 0x06, 0x0C, 0x18, 0x30, 0x30, 0x30, 0x00],
        '8' => [0x3C, 0x66, 0x66, 0x3C, 0x66, 0x66, 0x3C, 0x00],
        '9' => [0x3C, 0x66, 0x66, 0x3E, 0x06, 0x06, 0x3C, 0x00],
        'A' => [0x18, 0x3C, 0x66, 0x66, 0x7E, 0x66, 0x66, 0x00],
        'B' => [0x7C, 0x66, 0x66, 0x7C, 0x66, 0x66, 0x7C, 0x00],
        'C' => [0x3C, 0x66, 0x60, 0x60, 0x60, 0x66, 0x3C, 0x00],
        'D' => [0x78, 0x6C, 0x66, 0x66, 0x66, 0x6C, 0x78, 0x00],
        'E' => [0x7E, 0x60, 0x60, 0x78, 0x60, 0x60, 0x7E, 0x00],
        'F' => [0x7E, 0x60, 0x60, 0x78, 0x60, 0x60, 0x60, 0x00],
        'G' => [0x3C, 0x66, 0x60, 0x6E, 0x66, 0x66, 0x3E, 0x00],
        'H' => [0x66, 0x66, 0x66, 0x7E, 0x66, 0x66, 0x66, 0x00],
        'I' => [0x3C, 0x18, 0x18, 0x18, 0x18, 0x18, 0x3C, 0x00],
        'J' => [0x1E, 0x0C, 0x0C, 0x0C, 0x6C, 0x6C, 0x38, 0x00],
        'K' => [0x66, 0x6C, 0x78, 0x70, 0x78, 0x6C, 0x66, 0x00],
        'L' => [0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x7E, 0x00],
        'M' => [0x63, 0x77, 0x7F, 0x6B, 0x63, 0x63, 0x63, 0x00],
        'N' => [0x66, 0x76, 0x7E, 0x7E, 0x6E, 0x66, 0x66, 0x00],
        'O' => [0x3C, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x00],
        'P' => [0x7C, 0x66, 0x66, 0x7C, 0x60, 0x60, 0x60, 0x00],
        'Q' => [0x3C, 0x66, 0x66, 0x66, 0x6A, 0x6C, 0x36, 0x00],
        'R' => [0x7C, 0x66, 0x66, 0x7C, 0x6C, 0x66, 0x66, 0x00],
        'S' => [0x3C, 0x66, 0x60, 0x3C, 0x06, 0x66, 0x3C, 0x00],
        'T' => [0x7E, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x00],
        'U' => [0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x00],
        'V' => [0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x18, 0x00],
        'W' => [0x63, 0x63, 0x63, 0x6B, 0x7F, 0x77, 0x63, 0x00],
        'X' => [0x66, 0x66, 0x3C, 0x18, 0x3C, 0x66, 0x66, 0x00],
        'Y' => [0x66, 0x66, 0x66, 0x3C, 0x18, 0x18, 0x18, 0x00],
        'Z' => [0x7E, 0x06, 0x0C, 0x18, 0x30, 0x60, 0x7E, 0x00],
        'a' => [0x00, 0x00, 0x3C, 0x06, 0x3E, 0x66, 0x3E, 0x00],
        'b' => [0x60, 0x60, 0x7C, 0x66, 0x66, 0x66, 0x7C, 0x00],
        'c' => [0x00, 0x00, 0x3C, 0x60, 0x60, 0x60, 0x3C, 0x00],
        'd' => [0x06, 0x06, 0x3E, 0x66, 0x66, 0x66, 0x3E, 0x00],
        'e' => [0x00, 0x00, 0x3C, 0x66, 0x7E, 0x60, 0x3C, 0x00],
        'f' => [0x1C, 0x30, 0x7C, 0x30, 0x30, 0x30, 0x30, 0x00],
        'g' => [0x00, 0x00, 0x3E, 0x66, 0x66, 0x3E, 0x06, 0x3C],
        'h' => [0x60, 0x60, 0x7C, 0x66, 0x66, 0x66, 0x66, 0x00],
        'i' => [0x18, 0x00, 0x38, 0x18, 0x18, 0x18, 0x3C, 0x00],
        'j' => [0x0C, 0x00, 0x1C, 0x0C, 0x0C, 0x6C, 0x38, 0x00],
        'k' => [0x60, 0x60, 0x66, 0x6C, 0x78, 0x6C, 0x66, 0x00],
        'l' => [0x38, 0x18, 0x18, 0x18, 0x18, 0x18, 0x3C, 0x00],
        'm' => [0x00, 0x00, 0x66, 0x7F, 0x6B, 0x63, 0x63, 0x00],
        'n' => [0x00, 0x00, 0x7C, 0x66, 0x66, 0x66, 0x66, 0x00],
        'o' => [0x00, 0x00, 0x3C, 0x66, 0x66, 0x66, 0x3C, 0x00],
        'p' => [0x00, 0x00, 0x7C, 0x66, 0x66, 0x7C, 0x60, 0x60],
        'q' => [0x00, 0x00, 0x3E, 0x66, 0x66, 0x3E, 0x06, 0x06],
        'r' => [0x00, 0x00, 0x6E, 0x70, 0x60, 0x60, 0x60, 0x00],
        's' => [0x00, 0x00, 0x3E, 0x60, 0x3C, 0x06, 0x7C, 0x00],
        't' => [0x30, 0x30, 0x7C, 0x30, 0x30, 0x30, 0x1C, 0x00],
        'u' => [0x00, 0x00, 0x66, 0x66, 0x66, 0x66, 0x3E, 0x00],
        'v' => [0x00, 0x00, 0x66, 0x66, 0x66, 0x3C, 0x18, 0x00],
        'w' => [0x00, 0x00, 0x63, 0x63, 0x6B, 0x7F, 0x36, 0x00],
        'x' => [0x00, 0x00, 0x66, 0x3C, 0x18, 0x3C, 0x66, 0x00],
        'y' => [0x00, 0x00, 0x66, 0x66, 0x66, 0x3E, 0x06, 0x3C],
        'z' => [0x00, 0x00, 0x7E, 0x0C, 0x18, 0x30, 0x7E, 0x00],
        _ => [0x00, 0x3C, 0x24, 0x24, 0x24, 0x3C, 0x00, 0x00],
    }
}

fn fill_rect(
    fb: &mut [u32],
    fb_w: usize,
    fb_h: usize,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    color: u32,
) {
    let x_end = x.saturating_add(w).min(fb_w);
    let y_end = y.saturating_add(h).min(fb_h);
    let mut py = y;
    while py < y_end {
        let base = py * fb_w;
        let mut px = x;
        while px < x_end {
            fb[base + px] = color;
            px += 1;
        }
        py += 1;
    }
}

fn draw_char(fb: &mut [u32], fb_w: usize, fb_h: usize, x: usize, y: usize, ch: char, col: u32) {
    let bits = glyph_for(ch);
    let mut row = 0usize;
    while row < 8 {
        let mask = bits[row];
        if mask != 0 {
            let py = y + row;
            if py < fb_h {
                let mut bit = 0usize;
                while bit < 8 {
                    if (mask & (0x80 >> bit)) != 0 {
                        let px = x + bit;
                        if px < fb_w {
                            fb[py * fb_w + px] = col;
                        }
                    }
                    bit += 1;
                }
            }
        }
        row += 1;
    }
}

fn draw_text(
    fb: &mut [u32],
    fb_w: usize,
    fb_h: usize,
    mut x: usize,
    y: usize,
    text: &str,
    col: u32,
    max_x: usize,
) {
    for ch in text.chars() {
        if x + CHAR_W > max_x {
            break;
        }
        draw_char(fb, fb_w, fb_h, x, y, ch, col);
        x += CHAR_W;
    }
}

fn draw_text_bytes(
    fb: &mut [u32],
    fb_w: usize,
    fb_h: usize,
    mut x: usize,
    y: usize,
    bytes: &[u8],
    col: u32,
    max_x: usize,
) {
    for &b in bytes {
        if x + CHAR_W > max_x {
            break;
        }
        let ch = if (32..=126).contains(&b) {
            b as char
        } else {
            '?'
        };
        draw_char(fb, fb_w, fb_h, x, y, ch, col);
        x += CHAR_W;
    }
}

fn open_button_rect(w: usize) -> (usize, usize, usize, usize) {
    let bw = 176usize;
    let bx = w.saturating_sub(bw + 16);
    (bx, 10, bw, 28)
}

fn render(st: &ChatState) {
    let fb = unsafe { &mut *FB.0.get() };
    let w = st.w.clamp(320, FB_W);
    let h = st.h.clamp(200, FB_H);

    let bg = rgba(15, 19, 27, 255);
    let header_bg = rgba(26, 33, 46, 255);
    let card_bg = rgba(24, 30, 42, 255);
    let border = rgba(52, 65, 88, 255);
    let accent = rgba(58, 143, 229, 255);
    let warn_col = rgba(235, 166, 52, 255);
    let ok_col = rgba(76, 196, 114, 255);
    let err_col = rgba(224, 78, 78, 255);
    let user_bg = rgba(36, 62, 92, 255);
    let bot_bg = rgba(30, 44, 38, 255);
    let input_bg = rgba(22, 28, 39, 255);
    let text_col = rgba(235, 240, 248, 255);
    let muted_col = rgba(145, 160, 184, 255);

    // Clear background
    fill_rect(fb, w, h, 0, 0, w, h, bg);

    // Header bar (48px)
    fill_rect(fb, w, h, 0, 0, w, 48, header_bg);
    fill_rect(fb, w, h, 0, 47, w, 2, accent);

    let status_col = match st.status {
        2 => ok_col,
        3 | 4 | 5 => err_col,
        _ => warn_col,
    };
    fill_rect(fb, w, h, 16, 18, 12, 12, status_col);

    let (bx, by, bw, bh) = open_button_rect(w);
    if st.model_loaded {
        draw_text(fb, w, h, 36, 20, "MODELO: ", muted_col, bx.saturating_sub(8));
        draw_text_bytes(
            fb,
            w,
            h,
            36 + 8 * CHAR_W,
            20,
            &st.model_name[..st.model_name_len],
            text_col,
            bx.saturating_sub(8),
        );
    } else {
        draw_text(
            fb,
            w,
            h,
            36,
            20,
            "WASOS CHAT - LLM LOCAL",
            text_col,
            bx.saturating_sub(8),
        );
    }

    // Open button on right
    fill_rect(fb, w, h, bx, by, bw, bh, border);
    fill_rect(fb, w, h, bx + 1, by + 1, bw - 2, bh - 2, card_bg);
    draw_text(fb, w, h, bx + 14, by + 10, "[ Abrir .gguf (O) ]", text_col, bx + bw - 6);

    // Main area
    let input_top = h.saturating_sub(56);
    if !st.model_loaded {
        let cw = w.saturating_sub(48).min(640);
        let ch = 176usize;
        let cx = (w.saturating_sub(cw)) / 2;
        let cy = 48 + (input_top.saturating_sub(48 + ch)) / 2;
        fill_rect(fb, w, h, cx, cy, cw, ch, border);
        fill_rect(fb, w, h, cx + 1, cy + 1, cw - 2, ch - 2, card_bg);

        let max_x = cx + cw - 20;
        draw_text(
            fb,
            w,
            h,
            cx + 24,
            cy + 24,
            "Inferencia 100% sandboxed en .wasm + WGSL",
            text_col,
            max_x,
        );
        draw_text(
            fb,
            w,
            h,
            cx + 24,
            cy + 56,
            "1. Pulsa Ctrl+E para activar Modo ESTANCO",
            muted_col,
            max_x,
        );
        draw_text(
            fb,
            w,
            h,
            cx + 24,
            cy + 80,
            "2. Haz clic o pulsa O para abrir un .gguf",
            muted_col,
            max_x,
        );
        draw_text(
            fb,
            w,
            h,
            cx + 24,
            cy + 104,
            "3. Escribe abajo y pulsa Enter",
            muted_col,
            max_x,
        );

        let (msg, col) = match st.status {
            1 => ("Abriendo selector de modelo...", warn_col),
            3 => ("Error: formato GGUF no compatible", err_col),
            4 => ("Error GPU al cargar el modelo", err_col),
            5 => ("Selector cancelado o sin permisos", err_col),
            _ => ("Estado: esperando modelo local .gguf", warn_col),
        };
        draw_text(fb, w, h, cx + 24, cy + 140, msg, col, max_x);
    } else if st.history_len == 0 {
        draw_text(
            fb,
            w,
            h,
            24,
            72,
            "Modelo cargado en VRAM. Escribe un mensaje y pulsa Enter.",
            muted_col,
            w.saturating_sub(24),
        );
    } else {
        let mut y = 66usize;
        let bubble_w = w.saturating_sub(140).min(680);
        for i in 0..st.history_len {
            if y + 36 >= input_top {
                break;
            }
            let line = &st.history[i];
            let bx_line = if line.is_user {
                w.saturating_sub(bubble_w + 24)
            } else {
                24
            };
            let bg_line = if line.is_user { user_bg } else { bot_bg };
            let prefix = if line.is_user { "TU: " } else { "AI: " };
            let prefix_col = if line.is_user { accent } else { ok_col };
            fill_rect(fb, w, h, bx_line, y, bubble_w, 30, bg_line);
            draw_text(fb, w, h, bx_line + 12, y + 11, prefix, prefix_col, bx_line + bubble_w - 8);
            draw_text_bytes(
                fb,
                w,
                h,
                bx_line + 12 + 4 * CHAR_W,
                y + 11,
                &line.bytes[..line.len],
                text_col,
                bx_line + bubble_w - 8,
            );
            y += 38;
        }
    }

    // Bottom prompt bar (44px)
    let ix = 16usize;
    let iy = h.saturating_sub(52);
    let iw = w.saturating_sub(32);
    let ih = 40usize;
    fill_rect(fb, w, h, ix, iy, iw, ih, border);
    fill_rect(fb, w, h, ix + 1, iy + 1, iw - 2, ih - 2, input_bg);

    let max_ix = ix + iw - 14;
    if st.prompt_len == 0 {
        draw_text(
            fb,
            w,
            h,
            ix + 14,
            iy + 16,
            "Escribe un mensaje y pulsa Enter...",
            muted_col,
            max_ix,
        );
    } else {
        draw_text(fb, w, h, ix + 14, iy + 16, "> ", accent, max_ix);
        let text_x = ix + 14 + 2 * CHAR_W;
        draw_text_bytes(
            fb,
            w,
            h,
            text_x,
            iy + 16,
            &st.prompt[..st.prompt_len],
            text_col,
            max_ix.saturating_sub(CHAR_W),
        );
        let cur_x = (text_x + st.prompt_len * CHAR_W).min(max_ix.saturating_sub(CHAR_W));
        draw_char(fb, w, h, cur_x, iy + 16, '_', accent);
    }

    unsafe {
        let _ = surface_present(fb.as_ptr() as i32, w as i32, h as i32);
    }
}

fn trigger_pick(st: &mut ChatState) {
    if st.pick_pending {
        return;
    }
    let res = unsafe { fs_pick_open(FS_RIGHT_READ) };
    if res > 0 {
        load_model_from_handle(st, res);
    } else if res == FS_ABI_PENDING {
        st.pick_pending = true;
        st.status = 1;
        st.dirty = true;
    } else {
        st.status = 5;
        st.dirty = true;
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_init(width: i32, height: i32) {
    let st = unsafe { &mut *STATE.0.get() };
    st.w = (width.max(320) as usize).min(FB_W);
    st.h = (height.max(200) as usize).min(FB_H);
    st.dirty = true;
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_frame(_dt_ms: i32) {
    let st = unsafe { &mut *STATE.0.get() };

    if st.pick_pending {
        let res = unsafe { fs_pick_poll() };
        if res > 0 {
            st.pick_pending = false;
            load_model_from_handle(st, res);
        } else if res < 0 {
            st.pick_pending = false;
            st.status = 5;
            st.dirty = true;
        }
    }

    let ev = unsafe { &mut *EV_BUF.0.get() };
    while unsafe { input_poll(ev.as_mut_ptr() as i32) } > 0 {
        let kind = i32::from_le_bytes([ev[0], ev[1], ev[2], ev[3]]);
        let a = u32::from_le_bytes([ev[4], ev[5], ev[6], ev[7]]);
        let b = u32::from_le_bytes([ev[8], ev[9], ev[10], ev[11]]);
        match kind {
            EV_MOUSE_DOWN => {
                let mx = a as usize;
                let my = b as usize;
                let (bx, by, bw, bh) = open_button_rect(st.w);
                let in_open_btn = mx >= bx && mx < bx + bw && my >= by && my < by + bh;
                if !st.model_loaded || in_open_btn {
                    trigger_pick(st);
                }
            }
            EV_KEY_DOWN => {
                if a == KEY_ENTER {
                    run_inference(st);
                } else if a == KEY_BACKSPACE {
                    if st.prompt_len > 0 {
                        st.prompt_len -= 1;
                        st.dirty = true;
                    }
                } else if a == KEY_O && !st.model_loaded {
                    trigger_pick(st);
                }
            }
            EV_TEXT => {
                if (32..=126).contains(&a) && st.prompt_len < MAX_PROMPT_LEN {
                    st.prompt[st.prompt_len] = a as u8;
                    st.prompt_len += 1;
                    st.dirty = true;
                }
            }
            EV_RESIZE => {
                st.w = (a as usize).clamp(320, FB_W);
                st.h = (b as usize).clamp(200, FB_H);
                st.dirty = true;
            }
            _ => {}
        }
    }

    if st.dirty {
        st.dirty = false;
        render(st);
    }
}
