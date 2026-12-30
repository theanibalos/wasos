use super::*;
use wasos_protocol::{GpuBindEntryKind, GpuBindGroupEntry, GpuBufferUsage, GpuHandle};

const BAR: u32 = 56;
const APP: SessionId = SessionId(1);

fn submit_counted_frame(gpu: &mut GpuService) -> GpuHandle {
    let counter = gpu.create_buffer(APP, GpuBufferUsage::Storage, 4).unwrap();
    gpu.write_buffer(APP, counter, 0, &[0; 4]).unwrap();
    let group = gpu
        .create_bind_group(
            APP,
            &[GpuBindGroupEntry {
                binding: 0,
                kind: GpuBindEntryKind::StorageBufferReadWrite,
                handle: counter,
            }],
        )
        .unwrap();
    let shader = gpu
        .create_shader(
            APP,
            "@group(0) @binding(0) var<storage, read_write> counter: u32;
             @compute @workgroup_size(1) fn main() { counter += 1u; }",
        )
        .unwrap();
    let pipeline = gpu
        .create_compute_pipeline(APP, shader, "main", &[group])
        .unwrap();
    gpu.submit_commands(
        APP,
        &encode_gpu_commands(&[
            GpuCommand::BeginComputePass,
            GpuCommand::SetComputePipeline(pipeline),
            GpuCommand::SetBindGroup {
                group: 0,
                bind_group: group,
            },
            GpuCommand::DispatchWorkgroups { x: 1, y: 1, z: 1 },
            GpuCommand::EndComputePass,
            GpuCommand::Clear {
                r: 0.0,
                g: 1.0,
                b: 0.0,
                a: 1.0,
            },
        ]),
    )
    .unwrap();
    counter
}

fn redraw(hidden: bool) {
    let _guard = WINDOW_LOCK.lock().unwrap();
    let mut window = wasos_display::SdlWindow::open_gpu_window(
        "WasOS GQ04",
        DisplayConfig::new(320, 200, BAR, 1).unwrap(),
    )
    .unwrap();
    let mut gpu = GpuService::new();
    let (w, h) = window.pixel_size();
    gpu.attach_window(window.native_handle().unwrap(), w, h)
        .unwrap();
    let bar = [255, 0, 0, 255].repeat((w * BAR) as usize);
    let counter = submit_counted_frame(&mut gpu);
    if hidden {
        gpu.present_window_3d(APP, 0, 0, BAR, &[], None, None)
            .unwrap();
        let other = SessionId(2);
        gpu.submit_commands(
            other,
            &encode_gpu_commands(&[GpuCommand::Clear {
                r: 0.0,
                g: 0.0,
                b: 1.0,
                a: 1.0,
            }]),
        )
        .unwrap();
        gpu.present_window_3d(other, w, h, BAR, &bar, None, None)
            .unwrap();
        let blue = gpu.render_session_offscreen(other, w, h - BAR).unwrap();
        assert_eq!(blue.len(), (w * (h - BAR) * 4) as usize);
        assert!(blue.chunks_exact(4).all(|p| p == [0, 0, 255, 255]));
        gpu.close_session(other);
        let overlap = (0, BAR - 1, w, h - BAR);
        assert_eq!(
            gpu.present_window_3d(APP, w, h, BAR, &bar, Some(overlap), None),
            Err(GpuError::InvalidArgument)
        );
    }

    // Dos repintados sin leer entre medias: una lectura podría consumir el lote.
    for _ in 0..2 {
        window.poll_events(1);
        gpu.present_window_3d(APP, w, h, BAR, &bar, None, None)
            .unwrap();
    }
    let green = gpu.render_session_offscreen(APP, w, h - BAR).unwrap();
    assert_eq!(green.len(), (w * (h - BAR) * 4) as usize);
    assert!(green.chunks_exact(4).all(|p| p == [0, 255, 0, 255]));
    assert_eq!(
        gpu.read_buffer(APP, counter, 0, 4).unwrap(),
        1u32.to_le_bytes()
    );
    assert_eq!(gpu.budget_stats().inflight_work, 0);
    gpu.close_session(APP);
    assert_eq!(gpu.total_vram_bytes(), 0);
}

#[test]
fn gq04_present_once() {
    redraw(false);
}

#[test]
fn gq04_hidden_window_attack() {
    redraw(true);
}
