#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}

#[link(wasm_import_module = "wasos_v0")]
unsafe extern "C" {
    fn gpu_create_buffer(usage: i32, size: i32) -> i32;
    fn gpu_create_shader(ptr: i32, len: i32) -> i32;
    fn gpu_submit(ptr: i32, len: i32) -> i32;
}

const BAD_WGSL: &str = "not valid wgsl @@@";

#[unsafe(no_mangle)]
pub extern "C" fn wasos_init(_w: i32, _h: i32) {}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_frame(_dt_ms: i32) {
    // SAFETY: Punteros válidos y punteros OOB intencionales para validar rechazo en host.
    unsafe {
        let _ = gpu_create_shader(BAD_WGSL.as_ptr() as i32, BAD_WGSL.len() as i32);
        let _ = gpu_create_buffer(1, 512 * 1024 * 1024);
        let _ = gpu_submit(0x3fff_fff0, 64);
    }
}
