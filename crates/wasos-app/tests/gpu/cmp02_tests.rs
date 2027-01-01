use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use wasos_protocol::{
    AbiEvent, AbiEventKind, AppRoute, FileRights, GPU_MAX_FILE_UPLOAD_BYTES, Rect, VerifiedOrigin,
};

const WGSL_GATHER_FOUR: &str = r#"
@group(0) @binding(0) var<storage, read> in_vals: array<u32>;
@group(0) @binding(1) var<storage, read_write> out_vals: array<u32>;
@compute @workgroup_size(1)
fn cs_main(@builtin(global_invocation_id) gid: vec3u) {
    if (gid.x == 0u) {
        out_vals[0] = in_vals[0];
        out_vals[1] = in_vals[262144u];
        out_vals[2] = in_vals[262145u];
        out_vals[3] = in_vals[278527u];
    }
}"#;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("wasos-cmp02-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn esc(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

fn click_event() -> AbiEvent {
    AbiEvent {
        kind: AbiEventKind::MouseDown,
        a: 4,
        b: 4,
        c: 0,
    }
}

#[test]
fn cmp02_file_handle_chunk_upload_to_gpu_buffer() {
    let dir = TempDir::new("upload");
    // 1 MiB + 64 KiB = 1_114_112 bytes = 278_528 u32s (> 1 MiB chunk boundary & > 64 KiB Wasm memory!)
    let total_u32s: usize = 278_528;
    let total_bytes: usize = total_u32s * 4;
    let mut data = Vec::with_capacity(total_bytes);
    for i in 0..total_u32s {
        let v = (i as u32).wrapping_mul(0x9E37_79B1) ^ 0xA5A5_5A5A;
        data.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(dir.path().join("weights.bin"), &data).unwrap();

    let host = wasos_app::boot_desktop().unwrap();
    assert!(host.is_gpu_process());
    let tab = host
        .open_tab(VerifiedOrigin::local("cmp02-ok").unwrap())
        .unwrap();
    let s = host.tab_session(tab).unwrap();
    host.host_navigate(
        s,
        VerifiedOrigin::local("cmp02-ok").unwrap(),
        AppRoute::parse("/").unwrap(),
    )
    .unwrap();
    host.enable_session_compute_gpu_profile(s).unwrap();
    let _surf = host
        .create_tab_surface(tab, Rect::new(0, 56, 32, 32).unwrap())
        .unwrap();
    host.activate_tab(tab).unwrap();
    host.focus_session(s).unwrap();
    host.queue_picked_file(s, dir.path(), "weights.bin", FileRights::Read)
        .unwrap();

    let entry_bytes = b"cs_main";
    let shader_bytes = WGSL_GATHER_FOUR.as_bytes();
    let ent_p = 0usize;
    let ent_l = entry_bytes.len();
    let sh_p = 64usize;
    let sh_l = shader_bytes.len();

    let bg_entries_p = 4096usize;
    let bg_arr_p = 4160usize;
    let cmd_p = 4224usize;
    let out_p = 4480usize;
    let slice_p = 4608usize;

    let v0 = u32::from_le_bytes(data[0..4].try_into().unwrap());
    let v_mid0 = u32::from_le_bytes(data[262_144 * 4..262_144 * 4 + 4].try_into().unwrap());
    let v_mid1 = u32::from_le_bytes(data[262_145 * 4..262_145 * 4 + 4].try_into().unwrap());
    let v_last = u32::from_le_bytes(data[278_527 * 4..278_527 * 4 + 4].try_into().unwrap());

    // Single 64 KiB linear memory page proves 1.06 MiB never passes through wasm32 RAM.
    let wat = format!(
        r#"(module
        (import "wasos_v1" "input_poll" (func $input_poll (param i32) (result i32)))
        (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
        (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
        (import "wasos_v1" "handle_close" (func $fs_close (param i64) (result i32)))
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (import "wasos_v1" "gpu_submit" (func $sub (param i32 i32 i32) (result i64)))
        (memory (export "memory") 1 1)
        (data (i32.const {ent_p}) "{ent_esc}")
        (data (i32.const {sh_p}) "{sh_esc}")
        (global $next_req (mut i64) (i64.const 1))
        ;; 8192: SQ (64B), 8320: CQ (32B), 8448: desc
        (func $fs_pick_open (param $rights i32) (result i64)
            (local $req i64) (local $rc i32)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 64))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 1))
            (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $rights)))
            (local.set $rc (call $io_submit (i32.const 8192) (i32.const 1)))
            (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (i64.extend_i32_s (local.get $rc)))))
            (if (i32.ne (call $io_poll (i32.const 8320) (i32.const 1)) (i32.const 1)) (then (return (i64.const -5))))
            (if (i32.ne (i32.load (i32.const 8328)) (i32.const 0))
                (then (return (i64.extend_i32_s (i32.load (i32.const 8328))))))
            (i64.load (i32.const 8336)))
        (func $buf (param $u i32) (param $sz i32) (result i32)
            (i32.store (i32.const 8448) (local.get $u))
            (i32.store (i32.const 8452) (local.get $sz))
            (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 8448) (i32.const 8))))
        (func $upload (param $fh i64) (param $foff i64) (param $gh i32) (param $goff i32) (param $len i32) (result i32)
            (local $req i64) (local $rc i32)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 64))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 52))
            (i64.store (i32.const 8208) (local.get $fh))
            (i64.store (i32.const 8216) (local.get $foff))
            (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $gh)))
            (i64.store (i32.const 8232) (i64.extend_i32_u (local.get $goff)))
            (i32.store (i32.const 8244) (local.get $len))
            (local.set $rc (call $io_submit (i32.const 8192) (i32.const 1)))
            (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (local.get $rc))))
            (if (i32.ne (call $io_poll (i32.const 8320) (i32.const 1)) (i32.const 1)) (then (return (i32.const -5))))
            (i32.load (i32.const 8328)))
        (func $rbuf (param $h i32) (param $off i32) (param $out_ptr i32) (param $out_cap i32) (result i32)
            (local $req i64) (local $rc i32) (local $spins i32)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 64))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 50))
            (i64.store (i32.const 8208) (i64.extend_i32_u (local.get $h)))
            (i64.store (i32.const 8216) (i64.extend_i32_u (local.get $off)))
            (i32.store (i32.const 8248) (local.get $out_ptr))
            (i32.store (i32.const 8252) (local.get $out_cap))
            (local.set $rc (call $io_submit (i32.const 8192) (i32.const 1)))
            (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (local.get $rc))))
            (block $got
                (loop $wait
                    (local.set $rc (call $io_poll (i32.const 8320) (i32.const 1)))
                    (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (local.get $rc))))
                    (br_if $got (i32.gt_s (local.get $rc) (i32.const 0)))
                    (local.set $spins (i32.add (local.get $spins) (i32.const 1)))
                    (if (i32.ge_u (local.get $spins) (i32.const 100000)) (then (return (i32.const -5))))
                    (br $wait)))
            (i32.load (i32.const 8328)))
        (func $bg (param $ptr i32) (param $cnt i32) (result i32)
            (local $i i32) (local $src i32) (local $dst i32)
            (memory.fill (i32.const 8448) (i32.const 0) (i32.add (i32.const 4) (i32.mul (local.get $cnt) (i32.const 20))))
            (i32.store (i32.const 8448) (local.get $cnt))
            (local.set $i (i32.const 0))
            (block $done
                (loop $lp
                    (br_if $done (i32.ge_u (local.get $i) (local.get $cnt)))
                    (local.set $src (i32.add (local.get $ptr) (i32.mul (local.get $i) (i32.const 12))))
                    (local.set $dst (i32.add (i32.const 8452) (i32.mul (local.get $i) (i32.const 20))))
                    (i32.store (local.get $dst) (i32.load (local.get $src)))
                    (i32.store (i32.add (local.get $dst) (i32.const 4)) (i32.load (i32.add (local.get $src) (i32.const 4))))
                    (i32.store (i32.add (local.get $dst) (i32.const 8)) (i32.load (i32.add (local.get $src) (i32.const 8))))
                    (local.set $i (i32.add (local.get $i) (i32.const 1)))
                    (br $lp)))
            (i32.wrap_i64 (call $gpu_create (i32.const 4) (i32.const 8448) (i32.add (i32.const 4) (i32.mul (local.get $cnt) (i32.const 20))))))
        (func $sh (param $ptr i32) (param $len i32) (result i32)
            (i32.wrap_i64 (call $gpu_create (i32.const 5) (local.get $ptr) (local.get $len))))
        (func $pl_cs (param $sh i32) (param $ent_ptr i32) (param $ent_len i32) (param $bgs i32) (param $cnt i32) (result i32)
            (local $ent_off i32)
            (i32.store (i32.const 8448) (local.get $sh))
            (i32.store (i32.const 8452) (local.get $ent_len))
            (i32.store (i32.const 8456) (local.get $cnt))
            (if (i32.gt_u (local.get $cnt) (i32.const 0))
                (then (memory.copy (i32.const 8460) (local.get $bgs) (i32.mul (local.get $cnt) (i32.const 4)))))
            (local.set $ent_off (i32.add (i32.const 8460) (i32.mul (local.get $cnt) (i32.const 4))))
            (memory.copy (local.get $ent_off) (local.get $ent_ptr) (local.get $ent_len))
            (i32.wrap_i64 (call $gpu_create (i32.const 9) (i32.const 8448)
                (i32.add (i32.add (i32.const 12) (i32.mul (local.get $cnt) (i32.const 4))) (local.get $ent_len)))))
        (func (export "wasos_init") (param i32 i32))
        (func (export "wasos_frame") (param $dt i32)
            (local $fh i64) (local $in_b i32) (local $out_b i32) (local $slice_b i32)
            (local $sh_h i32) (local $bg_h i32) (local $cp i32)
            (drop (call $input_poll (i32.const 3968)))
            (if (i32.ne (local.get $dt) (i32.const 1)) (then (return)))

            (local.set $fh (call $fs_pick_open (i32.const 0)))
            (if (i64.le_s (local.get $fh) (i64.const 0)) (then unreachable))

            ;; Storage = 4
            (local.set $in_b (call $buf (i32.const 4) (i32.const {total_bytes})))
            (if (i32.le_s (local.get $in_b) (i32.const 0)) (then unreachable))
            (local.set $out_b (call $buf (i32.const 4) (i32.const 16)))
            (if (i32.le_s (local.get $out_b) (i32.const 0)) (then unreachable))
            (local.set $slice_b (call $buf (i32.const 4) (i32.const 16)))
            (if (i32.le_s (local.get $slice_b) (i32.const 0)) (then unreachable))

            ;; Direct multi-chunk upload > 1 MiB through a 64 KiB Wasm guest.
            (if (call $upload (local.get $fh) (i64.const 0) (local.get $in_b) (i32.const 0) (i32.const {total_bytes})) (then unreachable))

            ;; Partial upload starting exactly at 1 MiB offset.
            (if (call $upload (local.get $fh) (i64.const 1048576) (local.get $slice_b) (i32.const 0) (i32.const 16)) (then unreachable))
            (if (call $rbuf (local.get $slice_b) (i32.const 0) (i32.const {slice_p}) (i32.const 16)) (then unreachable))
            (if (i32.ne (i32.load (i32.const {slice_0})) (i32.const {v_mid0_i32})) (then unreachable))
            (if (i32.ne (i32.load (i32.const {slice_1})) (i32.const {v_mid1_i32})) (then unreachable))

            ;; Gather start, 1 MiB boundary, and tail on the GPU via WGSL compute.
            (i32.store (i32.const {bg_entries_p}) (i32.const 0))
            (i32.store (i32.const {bg_e0_k}) (i32.const 2))
            (i32.store (i32.const {bg_e0_h}) (local.get $in_b))
            (i32.store (i32.const {bg_e1_b}) (i32.const 1))
            (i32.store (i32.const {bg_e1_k}) (i32.const 3))
            (i32.store (i32.const {bg_e1_h}) (local.get $out_b))
            (local.set $bg_h (call $bg (i32.const {bg_entries_p}) (i32.const 2)))
            (if (i32.le_s (local.get $bg_h) (i32.const 0)) (then unreachable))
            (local.set $sh_h (call $sh (i32.const {sh_p}) (i32.const {sh_l})))
            (if (i32.le_s (local.get $sh_h) (i32.const 0)) (then unreachable))
            (i32.store (i32.const {bg_arr_p}) (local.get $bg_h))
            (local.set $cp (call $pl_cs (local.get $sh_h) (i32.const {ent_p}) (i32.const {ent_l}) (i32.const {bg_arr_p}) (i32.const 1)))
            (if (i32.le_s (local.get $cp) (i32.const 0)) (then unreachable))

            (i32.store8 (i32.const {cmd_p}) (i32.const 0x82))
            (i32.store16 (i32.const {c_len}) (i32.const 29))
            (i32.store8 (i32.const {c_b0}) (i32.const 13))
            (i32.store8 (i32.const {c_b1}) (i32.const 14))
            (i32.store (i32.const {c_cp}) (local.get $cp))
            (i32.store8 (i32.const {c_b6}) (i32.const 12))
            (i32.store (i32.const {c_g}) (i32.const 0))
            (i32.store (i32.const {c_bg}) (local.get $bg_h))
            (i32.store8 (i32.const {c_b15}) (i32.const 15))
            (i32.store (i32.const {c_x}) (i32.const 1))
            (i32.store (i32.const {c_y}) (i32.const 1))
            (i32.store (i32.const {c_z}) (i32.const 1))
            (i32.store8 (i32.const {c_b28}) (i32.const 16))
            (if (i32.wrap_i64 (call $sub (i32.const {cmd_p}) (i32.const 32) (i32.const 0))) (then unreachable))

            (if (call $rbuf (local.get $out_b) (i32.const 0) (i32.const {out_p}) (i32.const 16)) (then unreachable))
            (if (i32.ne (i32.load (i32.const {out_0})) (i32.const {v0_i32})) (then unreachable))
            (if (i32.ne (i32.load (i32.const {out_1})) (i32.const {v_mid0_i32})) (then unreachable))
            (if (i32.ne (i32.load (i32.const {out_2})) (i32.const {v_mid1_i32})) (then unreachable))
            (if (i32.ne (i32.load (i32.const {out_3})) (i32.const {v_last_i32})) (then unreachable))

            (if (call $fs_close (local.get $fh)) (then unreachable))
        ))"#,
        ent_esc = esc(entry_bytes),
        sh_esc = esc(shader_bytes),
        total_bytes = total_bytes,
        v0_i32 = v0 as i32,
        v_mid0_i32 = v_mid0 as i32,
        v_mid1_i32 = v_mid1 as i32,
        v_last_i32 = v_last as i32,
        bg_e0_k = bg_entries_p + 4,
        bg_e0_h = bg_entries_p + 8,
        bg_e1_b = bg_entries_p + 12,
        bg_e1_k = bg_entries_p + 16,
        bg_e1_h = bg_entries_p + 20,
        c_len = cmd_p + 1,
        c_b0 = cmd_p + 3,
        c_b1 = cmd_p + 4,
        c_cp = cmd_p + 5,
        c_b6 = cmd_p + 9,
        c_g = cmd_p + 10,
        c_bg = cmd_p + 14,
        c_b15 = cmd_p + 18,
        c_x = cmd_p + 19,
        c_y = cmd_p + 23,
        c_z = cmd_p + 27,
        c_b28 = cmd_p + 31,
        out_0 = out_p,
        out_1 = out_p + 4,
        out_2 = out_p + 8,
        out_3 = out_p + 12,
        slice_0 = slice_p,
        slice_1 = slice_p + 4,
    );
    let wasm = wat::parse_str(wat).unwrap();
    let app = host.spawn_abi_app(s, &wasm, 32, 32).unwrap();
    host.step_abi_app(s, app, 1, 10, vec![click_event()])
        .unwrap();

    host.close_tab(tab).unwrap();
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    assert_eq!(host.fs_stats().unwrap().active_grants, 0);
    host.shutdown();
}

#[test]
fn cmp02_unowned_file_oob_and_vram_quota_attack() {
    let dir = TempDir::new("attack");
    let secret = vec![0x42u8; 256];
    std::fs::write(dir.path().join("ro.bin"), &secret).unwrap();
    std::fs::write(dir.path().join("wo.bin"), b"").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.path().join("ro.bin"), dir.path().join("link.bin")).unwrap();

    let host = wasos_app::boot_desktop().unwrap();
    let tab1 = host
        .open_tab(VerifiedOrigin::local("cmp02-atk1").unwrap())
        .unwrap();
    let s1 = host.tab_session(tab1).unwrap();
    host.host_navigate(
        s1,
        VerifiedOrigin::local("cmp02-atk1").unwrap(),
        AppRoute::parse("/").unwrap(),
    )
    .unwrap();
    let tab2 = host
        .open_tab(VerifiedOrigin::local("cmp02-atk2").unwrap())
        .unwrap();
    let s2 = host.tab_session(tab2).unwrap();
    host.host_navigate(
        s2,
        VerifiedOrigin::local("cmp02-atk2").unwrap(),
        AppRoute::parse("/").unwrap(),
    )
    .unwrap();

    host.activate_tab(tab1).unwrap();
    host.focus_session(s1).unwrap();

    // O_NOFOLLOW symlink rejection is enforced at grant time inside IoOp::FsPickFile (-2 = PermissionDenied).
    #[cfg(unix)]
    {
        host.queue_picked_file(s1, dir.path(), "link.bin", FileRights::Read)
            .unwrap();
        let wat_sym = r#"(module
            (import "wasos_v1" "input_poll" (func $input_poll (param i32) (result i32)))
            (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
            (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
            (memory (export "memory") 1 1)
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param $dt i32)
                (drop (call $input_poll (i32.const 3968)))
                (if (i32.ne (local.get $dt) (i32.const 1)) (then (return)))
                (memory.fill (i32.const 8192) (i32.const 0) (i32.const 64))
                (i64.store (i32.const 8192) (i64.const 1))
                (i32.store16 (i32.const 8200) (i32.const 1))
                (i64.store (i32.const 8224) (i64.const 0))
                (if (i32.ne (call $io_submit (i32.const 8192) (i32.const 1)) (i32.const 1)) (then unreachable))
                (if (i32.ne (call $io_poll (i32.const 8320) (i32.const 1)) (i32.const 1)) (then unreachable))
                (if (i32.ne (i32.load (i32.const 8328)) (i32.const -2)) (then unreachable))
            ))"#;
        let wasm_sym = wat::parse_str(wat_sym).unwrap();
        let app_sym = host.spawn_abi_app(s1, &wasm_sym, 32, 32).unwrap();
        host.step_abi_app(s1, app_sym, 1, 5, vec![click_event()])
            .unwrap();
    }

    host.queue_picked_file(s1, dir.path(), "ro.bin", FileRights::Read)
        .unwrap();
    host.queue_picked_file(s1, dir.path(), "wo.bin", FileRights::Write)
        .unwrap();

    let over_upload = (GPU_MAX_FILE_UPLOAD_BYTES + 4) as i32;
    let over_vram = (33 * 1024 * 1024) as i32;
    let wat1 = format!(
        r#"(module
        (import "wasos_v1" "input_poll" (func $input_poll (param i32) (result i32)))
        (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
        (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
        (import "wasos_v1" "handle_close" (func $fs_close (param i64) (result i32)))
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (memory (export "memory") 1 1)
        (global $next_req (mut i64) (i64.const 1))
        (func $fs_pick_open (param $rights i32) (result i64)
            (local $req i64) (local $rc i32)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 64))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 1))
            (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $rights)))
            (local.set $rc (call $io_submit (i32.const 8192) (i32.const 1)))
            (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (i64.extend_i32_s (local.get $rc)))))
            (if (i32.ne (call $io_poll (i32.const 8320) (i32.const 1)) (i32.const 1)) (then (return (i64.const -5))))
            (if (i32.ne (i32.load (i32.const 8328)) (i32.const 0))
                (then (return (i64.extend_i32_s (i32.load (i32.const 8328))))))
            (i64.load (i32.const 8336)))
        (func $buf (param $u i32) (param $sz i32) (result i32)
            (i32.store (i32.const 8448) (local.get $u))
            (i32.store (i32.const 8452) (local.get $sz))
            (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 8448) (i32.const 8))))
        (func $upload (param $fh i64) (param $foff i64) (param $gh i32) (param $goff i32) (param $len i32) (result i32)
            (local $req i64) (local $rc i32)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 64))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 52))
            (i64.store (i32.const 8208) (local.get $fh))
            (i64.store (i32.const 8216) (local.get $foff))
            (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $gh)))
            (i64.store (i32.const 8232) (i64.extend_i32_u (local.get $goff)))
            (i32.store (i32.const 8244) (local.get $len))
            (local.set $rc (call $io_submit (i32.const 8192) (i32.const 1)))
            (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (local.get $rc))))
            (if (i32.ne (call $io_poll (i32.const 8320) (i32.const 1)) (i32.const 1)) (then (return (i32.const -5))))
            (i32.load (i32.const 8328)))
        (func (export "wasos_init") (param i32 i32)
            ;; Canary pattern at offset 512.
            (i32.store (i32.const 512) (i32.const 0x13572468))
            (i32.store (i32.const 516) (i32.const 0x24681357))
        )
        (func (export "wasos_frame") (param $dt i32)
            (local $ro i64) (local $wo i64) (local $gbuf i32)
            (drop (call $input_poll (i32.const 3968)))
            (if (i32.ne (local.get $dt) (i32.const 1)) (then (return)))

            (local.set $ro (call $fs_pick_open (i32.const 0)))
            (if (i64.le_s (local.get $ro) (i64.const 0)) (then unreachable))
            (local.set $gbuf (call $buf (i32.const 4) (i32.const 32)))
            (if (i32.le_s (local.get $gbuf) (i32.const 0)) (then unreachable))

            ;; Unowned/fake FileHandle -> -1 (InvalidArg, absent from session HandleTable)
            (if (i32.ne (call $upload (i64.const 999) (i64.const 0) (local.get $gbuf) (i32.const 0) (i32.const 16)) (i32.const -1)) (then unreachable))
            ;; Alignment / zero len / zero handle -> -1 (InvalidArg); negative offset -> -2 (PermissionDenied)
            (if (i32.ne (call $upload (local.get $ro) (i64.const 0) (local.get $gbuf) (i32.const 2) (i32.const 4)) (i32.const -1)) (then unreachable))
            (if (i32.ne (call $upload (local.get $ro) (i64.const 0) (local.get $gbuf) (i32.const 0) (i32.const 6)) (i32.const -1)) (then unreachable))
            (if (i32.ne (call $upload (local.get $ro) (i64.const 0) (local.get $gbuf) (i32.const 0) (i32.const 0)) (i32.const -1)) (then unreachable))
            (if (i32.ne (call $upload (local.get $ro) (i64.const -1) (local.get $gbuf) (i32.const 0) (i32.const 4)) (i32.const -2)) (then unreachable))
            (if (i32.ne (call $upload (local.get $ro) (i64.const 0) (i32.const 0) (i32.const 0) (i32.const 4)) (i32.const -1)) (then unreachable))
            ;; Exceeds GPU_MAX_FILE_UPLOAD_BYTES -> -4 (QuotaExceeded)
            (if (i32.ne (call $upload (local.get $ro) (i64.const 0) (local.get $gbuf) (i32.const 0) (i32.const {over_upload})) (i32.const -4)) (then unreachable))
            ;; OOB file offset + len (256-byte file) -> -11 (IoError from ShortRead)
            (if (i32.ne (call $upload (local.get $ro) (i64.const 240) (local.get $gbuf) (i32.const 0) (i32.const 32)) (i32.const -11)) (then unreachable))
            ;; OOB GPU buffer offset + len (32-byte buffer) -> -1 (InvalidArg)
            (if (i32.ne (call $upload (local.get $ro) (i64.const 0) (local.get $gbuf) (i32.const 0) (i32.const 64)) (i32.const -1)) (then unreachable))
            ;; Session VRAM quota exceeded without compute profile -> -4 (QuotaExceeded)
            (if (i32.ne (call $buf (i32.const 4) (i32.const {over_vram})) (i32.const -4)) (then unreachable))

            ;; Revoke ro handle via handle_close then retry -> -1 (InvalidArg, handle removed)
            (if (call $fs_close (local.get $ro)) (then unreachable))
            (if (i32.ne (call $upload (local.get $ro) (i64.const 0) (local.get $gbuf) (i32.const 0) (i32.const 16)) (i32.const -1)) (then unreachable))

            ;; Canary in wasm32 linear memory must remain untouched.
            (if (i32.ne (i32.load (i32.const 512)) (i32.const 0x13572468)) (then unreachable))
            (if (i32.ne (i32.load (i32.const 516)) (i32.const 0x24681357)) (then unreachable))
        ))"#
    );
    let wasm1 = wat::parse_str(wat1).unwrap();
    let app1 = host.spawn_abi_app(s1, &wasm1, 32, 32).unwrap();
    host.step_abi_app(s1, app1, 1, 10, vec![click_event()])
        .unwrap();

    // Check write-only FileHandle rejection (-2 = PermissionDenied) in a second frame (fresh activation).
    let wat_wo = r#"(module
        (import "wasos_v1" "input_poll" (func $input_poll (param i32) (result i32)))
        (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
        (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
        (import "wasos_v1" "handle_close" (func $fs_close (param i64) (result i32)))
        (import "wasos_v1" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
        (memory (export "memory") 1 1)
        (global $next_req (mut i64) (i64.const 1))
        (func $fs_pick_open (param $rights i32) (result i64)
            (local $req i64) (local $rc i32)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 64))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 1))
            (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $rights)))
            (local.set $rc (call $io_submit (i32.const 8192) (i32.const 1)))
            (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (i64.extend_i32_s (local.get $rc)))))
            (if (i32.ne (call $io_poll (i32.const 8320) (i32.const 1)) (i32.const 1)) (then (return (i64.const -5))))
            (if (i32.ne (i32.load (i32.const 8328)) (i32.const 0))
                (then (return (i64.extend_i32_s (i32.load (i32.const 8328))))))
            (i64.load (i32.const 8336)))
        (func $buf (param $u i32) (param $sz i32) (result i32)
            (i32.store (i32.const 8448) (local.get $u))
            (i32.store (i32.const 8452) (local.get $sz))
            (i32.wrap_i64 (call $gpu_create (i32.const 1) (i32.const 8448) (i32.const 8))))
        (func $upload (param $fh i64) (param $foff i64) (param $gh i32) (param $goff i32) (param $len i32) (result i32)
            (local $req i64) (local $rc i32)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 64))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 52))
            (i64.store (i32.const 8208) (local.get $fh))
            (i64.store (i32.const 8216) (local.get $foff))
            (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $gh)))
            (i64.store (i32.const 8232) (i64.extend_i32_u (local.get $goff)))
            (i32.store (i32.const 8244) (local.get $len))
            (local.set $rc (call $io_submit (i32.const 8192) (i32.const 1)))
            (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (local.get $rc))))
            (if (i32.ne (call $io_poll (i32.const 8320) (i32.const 1)) (i32.const 1)) (then (return (i32.const -5))))
            (i32.load (i32.const 8328)))
        (func (export "wasos_init") (param i32 i32))
        (func (export "wasos_frame") (param $dt i32)
            (local $wo i64) (local $gbuf i32)
            (drop (call $input_poll (i32.const 3968)))
            (if (i32.ne (local.get $dt) (i32.const 1)) (then (return)))
            (local.set $wo (call $fs_pick_open (i32.const 1)))
            (if (i64.le_s (local.get $wo) (i64.const 0)) (then unreachable))
            (local.set $gbuf (call $buf (i32.const 4) (i32.const 32)))
            (if (i32.le_s (local.get $gbuf) (i32.const 0)) (then unreachable))
            ;; Write-only file handle cannot be uploaded to GPU -> -2 (PermissionDenied)
            (if (i32.ne (call $upload (local.get $wo) (i64.const 0) (local.get $gbuf) (i32.const 0) (i32.const 16)) (i32.const -2)) (then unreachable))
            (if (call $fs_close (local.get $wo)) (then unreachable))
        ))"#;
    let wasm_wo = wat::parse_str(wat_wo).unwrap();
    let app_wo = host.spawn_abi_app(s1, &wasm_wo, 32, 32).unwrap();
    host.step_abi_app(s1, app_wo, 1, 20, vec![click_event()])
        .unwrap();

    // Cross-session attack: tab2 holds its own file, tries to upload into tab1's GPU buffer handle (1).
    host.activate_tab(tab2).unwrap();
    host.focus_session(s2).unwrap();
    host.queue_picked_file(s2, dir.path(), "ro.bin", FileRights::Read)
        .unwrap();
    let wat2 = r#"(module
        (import "wasos_v1" "input_poll" (func $input_poll (param i32) (result i32)))
        (import "wasos_v1" "io_submit" (func $io_submit (param i32 i32) (result i32)))
        (import "wasos_v1" "io_poll" (func $io_poll (param i32 i32) (result i32)))
        (memory (export "memory") 1 1)
        (global $next_req (mut i64) (i64.const 1))
        (func $fs_pick_open (param $rights i32) (result i64)
            (local $req i64) (local $rc i32)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 64))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 1))
            (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $rights)))
            (local.set $rc (call $io_submit (i32.const 8192) (i32.const 1)))
            (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (i64.extend_i32_s (local.get $rc)))))
            (if (i32.ne (call $io_poll (i32.const 8320) (i32.const 1)) (i32.const 1)) (then (return (i64.const -5))))
            (if (i32.ne (i32.load (i32.const 8328)) (i32.const 0))
                (then (return (i64.extend_i32_s (i32.load (i32.const 8328))))))
            (i64.load (i32.const 8336)))
        (func $upload (param $fh i64) (param $foff i64) (param $gh i32) (param $goff i32) (param $len i32) (result i32)
            (local $req i64) (local $rc i32)
            (local.set $req (global.get $next_req))
            (global.set $next_req (i64.add (local.get $req) (i64.const 1)))
            (memory.fill (i32.const 8192) (i32.const 0) (i32.const 64))
            (i64.store (i32.const 8192) (local.get $req))
            (i32.store16 (i32.const 8200) (i32.const 52))
            (i64.store (i32.const 8208) (local.get $fh))
            (i64.store (i32.const 8216) (local.get $foff))
            (i64.store (i32.const 8224) (i64.extend_i32_u (local.get $gh)))
            (i64.store (i32.const 8232) (i64.extend_i32_u (local.get $goff)))
            (i32.store (i32.const 8244) (local.get $len))
            (local.set $rc (call $io_submit (i32.const 8192) (i32.const 1)))
            (if (i32.lt_s (local.get $rc) (i32.const 0)) (then (return (local.get $rc))))
            (if (i32.ne (call $io_poll (i32.const 8320) (i32.const 1)) (i32.const 1)) (then (return (i32.const -5))))
            (i32.load (i32.const 8328)))
        (func (export "wasos_init") (param i32 i32))
        (func (export "wasos_frame") (param $dt i32)
            (local $fh i64)
            (drop (call $input_poll (i32.const 3968)))
            (if (i32.ne (local.get $dt) (i32.const 1)) (then (return)))
            (local.set $fh (call $fs_pick_open (i32.const 0)))
            (if (i64.le_s (local.get $fh) (i64.const 0)) (then unreachable))
            ;; GPU handle 1 belongs to tab1 -> must be denied (-1 = InvalidArg, absent from tab2 HandleTable).
            (if (i32.ne (call $upload (local.get $fh) (i64.const 0) (i32.const 1) (i32.const 0) (i32.const 16)) (i32.const -1)) (then unreachable))
        ))"#;
    let wasm2 = wat::parse_str(wat2).unwrap();
    let app2 = host.spawn_abi_app(s2, &wasm2, 32, 32).unwrap();
    host.step_abi_app(s2, app2, 1, 30, vec![click_event()])
        .unwrap();

    host.close_tab(tab1).unwrap();
    host.close_tab(tab2).unwrap();
    assert_eq!(host.gpu_stats().unwrap().total_vram_bytes, 0);
    assert_eq!(host.fs_stats().unwrap().active_grants, 0);
    host.shutdown();
}
