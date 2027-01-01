#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}

#[link(wasm_import_module = "wasos_v1")]
unsafe extern "C" {
    fn gpu_create(kind: i32, desc_ptr: i32, desc_len: i32) -> i64;
    fn gpu_submit(ptr: i32, len: i32, flags: i32) -> i64;
}

const GPU_KIND_BUFFER: i32 = 1;
const GPU_KIND_SHADER: i32 = 5;
const BAD_WGSL: &str = "not valid wgsl @@@";

#[unsafe(no_mangle)]
pub extern "C" fn wasos_init(_w: i32, _h: i32) {}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_frame(_dt_ms: i32) {
    let mut buf_desc = [0u8; 8];
    buf_desc[0..4].copy_from_slice(&1u32.to_le_bytes());
    buf_desc[4..8].copy_from_slice(&(512u32 * 1024 * 1024).to_le_bytes());
    // SAFETY: Punteros válidos y punteros OOB intencionales para validar rechazo en host.
    unsafe {
        let _ = gpu_create(GPU_KIND_SHADER, BAD_WGSL.as_ptr() as i32, BAD_WGSL.len() as i32);
        let _ = gpu_create(GPU_KIND_BUFFER, buf_desc.as_ptr() as i32, 8);
        let _ = gpu_submit(0x3fff_fff0, 64, 0);
    }
}
