//! Declaraciones crudas de los imports estándar de la ABI `wasos_v0`.
//!
//! El host valida sus firmas en `crates/wasos-worker/src/abi/validate.rs`.
//! Este módulo es interno del SDK; las apps no necesitan escribir `extern "C"` ni `unsafe`.

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "wasos_v0")]
unsafe extern "C" {
    // Núcleo
    pub fn surface_present(ptr: i32, width: i32, height: i32) -> i32;
    pub fn input_poll(out_ptr: i32) -> i32;
    pub fn input_capture(enable: i32) -> i32;
    pub fn gamepad_state(pad: i32, out_ptr: i32) -> i32;
    pub fn time_now_ms() -> i64;
    pub fn random_get(buf_ptr: i32, buf_len: i32) -> i32;
    pub fn log(ptr: i32, len: i32) -> i32;
    pub fn nav_request(ptr: i32, len: i32, mode: i32) -> i32;

    // GPU
    pub fn gpu_create_buffer(usage: i32, size: i32) -> i32;
    pub fn gpu_write_buffer(handle: i32, offset: i32, ptr: i32, len: i32) -> i32;
    pub fn gpu_read_buffer(handle: i32, offset: i32, dst_ptr: i32, len: i32) -> i32;
    pub fn gpu_upload_from_file(
        file_handle: i64,
        file_offset: i64,
        gpu_buf: i32,
        gpu_offset: i32,
        len: i32,
    ) -> i32;
    pub fn gpu_create_texture(width: i32, height: i32, format: i32) -> i32;
    pub fn gpu_write_texture(handle: i32, bytes_per_row: i32, ptr: i32, len: i32) -> i32;
    pub fn gpu_write_texture_region(
        handle: i32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        bytes_per_row: i32,
        ptr: i32,
        len: i32,
    ) -> i32;
    pub fn gpu_copy_buffer(src: i32, src_offset: i32, dst: i32, dst_offset: i32, len: i32) -> i32;
    pub fn gpu_copy_texture(
        src: i32,
        src_x: i32,
        src_y: i32,
        dst: i32,
        dst_x: i32,
        dst_y: i32,
        width: i32,
        height: i32,
    ) -> i32;
    pub fn gpu_create_texture_pipeline(
        shader: i32,
        layout: i32,
        flags: i32,
        planes_ptr: i32,
        plane_count: i32,
    ) -> i32;
    pub fn gpu_create_render_target(width: i32, height: i32, format: i32) -> i32;
    pub fn gpu_create_bind_group(entries_ptr: i32, entry_count: i32) -> i32;
    pub fn gpu_create_bind_group_pipeline(
        shader: i32,
        layout: i32,
        flags: i32,
        bg_ptr: i32,
        bg_count: i32,
    ) -> i32;
    pub fn gpu_create_compute_pipeline(
        shader: i32,
        entry_ptr: i32,
        entry_len: i32,
        bg_ptr: i32,
        bg_count: i32,
    ) -> i32;
    pub fn gpu_create_shader(ptr: i32, len: i32) -> i32;
    pub fn gpu_create_pipeline(shader: i32, layout: i32, flags: i32) -> i32;
    pub fn gpu_submit(ptr: i32, len: i32) -> i32;
    pub fn gpu_caps(out_ptr: i32, out_len: i32) -> i32;
    pub fn gpu_submit_tracked(ptr: i32, len: i32) -> i64;
    pub fn gpu_poll_ticket(ticket: i64) -> i32;
    pub fn gpu_read_start(handle: i32, offset: i32, len: i32) -> i64;
    pub fn gpu_read_texture_start(handle: i32, x: i32, y: i32, width: i32, height: i32) -> i64;
    pub fn gpu_read_poll(read_id: i64) -> i32;
    pub fn gpu_read_take(read_id: i64, dst_ptr: i32, dst_cap: i32) -> i32;
    pub fn gpu_read_cancel(read_id: i64) -> i32;
    pub fn gpu_destroy(handle: i32) -> i32;

    // Recursos (.wasman)
    pub fn resource_info(index: i32, out_ptr: i32) -> i32;
    pub fn resource_read_start(res_id: i64, offset: i64, len: i32) -> i64;
    pub fn resource_read_poll(req_id: i64, out_ptr: i32, out_cap: i32) -> i32;
    pub fn resource_read_cancel(req_id: i64) -> i32;

    // Audio PCM
    pub fn audio_open(rate: i32, channels: i32, format: i32, ring_bytes: i32) -> i32;
    pub fn audio_write_pcm(id: i32, ptr: i32, len: i32) -> i32;
    pub fn audio_clock_ms(id: i32) -> i64;
    pub fn audio_close(id: i32) -> i32;

    // Red (fetch + WebSocket)
    pub fn fetch_start(
        method: i32,
        url_ptr: i32,
        url_len: i32,
        body_ptr: i32,
        body_len: i32,
    ) -> i64;
    pub fn fetch_poll(req_id: i64, out_ptr: i32, out_cap: i32) -> i32;
    pub fn fetch_cancel(req_id: i64) -> i32;
    pub fn ws_open(url_ptr: i32, url_len: i32) -> i64;
    pub fn ws_send(id: i64, kind: i32, ptr: i32, len: i32) -> i32;
    pub fn ws_recv(id: i64, out_ptr: i32, out_cap: i32) -> i32;
    pub fn ws_close(id: i64) -> i32;

    // Archivos
    pub fn fs_pick_open(rights: i32) -> i64;
    pub fn fs_pick_poll() -> i64;
    pub fn fs_pick_cancel() -> i32;
    pub fn fs_read(handle: i64, offset: i64, out_ptr: i32, out_cap: i32) -> i32;
    pub fn fs_write(handle: i64, ptr: i32, len: i32) -> i32;
    pub fn fs_close(handle: i64) -> i32;
    pub fn fs_dir_pick_open(rights: i32) -> i64;
    pub fn fs_dir_pick_poll() -> i64;
    pub fn fs_dir_pick_cancel() -> i32;
    pub fn fs_dir_list(dir: i64, sub_ptr: i32, sub_len: i32, out_ptr: i32, out_cap: i32) -> i32;
    pub fn fs_dir_open_file(dir: i64, path_ptr: i32, path_len: i32, rights: i32) -> i64;
    pub fn fs_dir_close(dir: i64) -> i32;

    // Portapapeles
    pub fn clipboard_read(out_ptr: i32, out_cap: i32) -> i32;
    pub fn clipboard_write(ptr: i32, len: i32) -> i32;

    // Media
    pub fn media_open(source_handle: i64) -> i64;
    pub fn media_open_url(url_ptr: i32, url_len: i32) -> i64;
    pub fn media_decode_image(
        src_ptr: i32,
        src_len: i32,
        max_w: i32,
        max_h: i32,
        dst_ptr: i32,
        dst_cap: i32,
        meta_ptr: i32,
    ) -> i32;
    pub fn media_info(handle: i64, out_ptr: i32, out_cap: i32) -> i32;
    pub fn media_set_paused(handle: i64, paused: i32) -> i32;
    pub fn media_set_volume(handle: i64, vol_permille: i32) -> i32;
    pub fn media_video_planes(handle: i64, out_ptr: i32, out_cap: i32) -> i32;
    pub fn media_seek(handle: i64, position_ms: i64) -> i32;
    pub fn media_poll_frame(handle: i64, out_ptr: i32, out_cap: i32) -> i32;
    pub fn media_release_frame(handle: i64, generation: i64, frame_id: i64) -> i32;
    pub fn media_close(handle: i64) -> i32;

    // Almacenamiento clave-valor por origen
    pub fn storage_get(key_ptr: i32, key_len: i32, out_ptr: i32, out_cap: i32) -> i32;
    pub fn storage_set(key_ptr: i32, key_len: i32, val_ptr: i32, val_len: i32) -> i32;
    pub fn storage_delete(key_ptr: i32, key_len: i32) -> i32;

    // Servidor local loopback
    pub fn local_listen(host_ptr: i32, host_len: i32, port: i32) -> i64;
    pub fn local_accept(listener_id: i64) -> i64;
    pub fn local_recv(conn_id: i64, out_ptr: i32, out_cap: i32) -> i32;
    pub fn local_send(conn_id: i64, ptr: i32, len: i32) -> i32;
    pub fn local_close_conn(conn_id: i64) -> i32;
    pub fn local_close_listener(listener_id: i64) -> i32;
}
