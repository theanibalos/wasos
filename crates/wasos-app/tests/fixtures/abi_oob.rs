#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}

#[link(wasm_import_module = "wasos_v1")]
unsafe extern "C" {
    fn surface_present(ptr: i32, width: i32, height: i32) -> i32;
    fn input_poll(out_ptr: i32) -> i32;
}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_init(_width: i32, _height: i32) {}

#[unsafe(no_mangle)]
pub extern "C" fn wasos_frame(_dt_ms: i32) {
    // SAFETY: Intenta direcciones inválidas; el host debe devolver -2 sin atrapar ni corromper memoria.
    unsafe {
        let _ = input_poll(0x7FFF_FFF0);
        let _ = surface_present(0x7FFF_FFF0, 32, 32);
    }
}
