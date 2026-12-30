use wasos_gpu::ProcessGpuService;
use wasos_protocol::{
    GpuBridge, GpuBufferUsage, GpuError, GpuExecutionBudget, GpuLimits, GpuReadId, SessionId,
};

fn pending_read() -> (ProcessGpuService, SessionId, GpuReadId) {
    let mut gpu = ProcessGpuService::new(
        env!("CARGO_BIN_EXE_wasos-gpu-child").into(),
        vec!["--gpu-child".into()],
        GpuLimits::default(),
        GpuExecutionBudget::default(),
    )
    .unwrap();
    let session = SessionId(1);
    let buffer = gpu
        .create_buffer(session, GpuBufferUsage::Storage, 16)
        .unwrap();
    let id = gpu.read_buffer_start(session, buffer, 0, 16).unwrap();
    (gpu, session, id)
}

#[test]
fn read_retirement_cancel_requires_owner_and_ack() {
    let (mut gpu, session, id) = pending_read();
    let pid = gpu.child_pid().unwrap();
    assert_eq!(
        gpu.read_buffer_cancel(SessionId(2), id),
        Err(GpuError::PermissionDenied)
    );
    gpu.read_buffer_cancel(session, id).unwrap();
    assert_eq!(gpu.child_pid(), Some(pid));
    assert_eq!(
        gpu.read_buffer_take(session, id, 16),
        Err(GpuError::InvalidHandle)
    );
    assert_eq!(
        gpu.read_buffer_cancel(session, id),
        Err(GpuError::InvalidHandle)
    );
}

#[cfg(target_os = "linux")]
#[test]
fn read_retirement_cancel_lost_ack_attack() {
    let (mut gpu, session, id) = pending_read();
    let pid = gpu.child_pid().unwrap();
    // SAFETY: el proceso pertenece al proveedor de esta prueba y sigue sin recoger.
    assert_eq!(unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) }, 0);
    assert!(gpu.read_buffer_cancel(session, id).is_err());
    assert_eq!(gpu.child_pid(), None);
    assert_eq!(gpu.total_vram_bytes(), 0);
    assert_eq!(
        gpu.read_buffer_poll(session, id),
        Err(GpuError::InvalidHandle)
    );
    gpu.recover_from_failure();
    let buffer = gpu
        .create_buffer(session, GpuBufferUsage::Storage, 16)
        .unwrap();
    let new_id = gpu.read_buffer_start(session, buffer, 0, 16).unwrap();
    assert!(new_id.0 > id.0);
    assert_eq!(
        gpu.read_buffer_take(session, id, 16),
        Err(GpuError::InvalidHandle)
    );
    gpu.read_buffer_cancel(session, new_id).unwrap();
}
