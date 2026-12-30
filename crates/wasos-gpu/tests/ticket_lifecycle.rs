use wasos_gpu::ProcessGpuService;
use wasos_protocol::{
    GpuBridge, GpuCommand, GpuError, GpuExecutionBudget, GpuLimits, GpuTicket, SessionId,
    encode_gpu_commands,
};

fn service() -> ProcessGpuService {
    ProcessGpuService::new(
        env!("CARGO_BIN_EXE_wasos-gpu-child").into(),
        vec!["--gpu-child".into()],
        GpuLimits::default(),
        GpuExecutionBudget::new(4, 8, 2, 2, 3, 2_000).unwrap(),
    )
    .unwrap()
}

fn frame() -> Vec<u8> {
    encode_gpu_commands(&[GpuCommand::Clear {
        r: 0.0,
        g: 1.0,
        b: 0.0,
        a: 1.0,
    }])
}

#[test]
fn ticket_lifecycle_repeated_presentation() {
    let mut gpu = service();
    let session = SessionId(1);
    let commands = frame();
    for _ in 0..32 {
        gpu.submit_commands(session, &commands).unwrap();
        let id = gpu.submission_id(session).unwrap();
        let pixels = gpu.render_session_offscreen(session, 8, 8).unwrap();
        assert_eq!(&pixels[..4], &[0, 255, 0, 255]);
        assert_eq!(gpu.budget_stats().inflight_work, 0);
        // Una consulta ajena distingue un ID retirado de un registro huérfano
        // en el host, aunque el auxiliar ya haya descartado su copia.
        assert_eq!(
            gpu.poll_ticket(SessionId(2), GpuTicket(id)),
            Err(GpuError::InvalidHandle)
        );
        assert_eq!(
            gpu.poll_ticket(session, GpuTicket(id)),
            Err(GpuError::InvalidHandle)
        );
    }
}

#[test]
fn ticket_lifecycle_quota_and_foreign_session_attack() {
    let mut gpu = service();
    let (a, b) = (SessionId(1), SessionId(2));
    let commands = frame();
    let first = gpu.submit_commands_tracked(a, &commands).unwrap();
    let last = gpu.submit_commands_tracked(a, &commands).unwrap();
    assert_eq!(
        gpu.submit_commands_tracked(a, &commands),
        Err(GpuError::QuotaExceeded)
    );
    assert_eq!(gpu.submission_id(a), Some(last.0));
    let other = gpu.submit_commands_tracked(b, &commands).unwrap();
    assert_eq!(
        gpu.submit_commands_tracked(b, &commands),
        Err(GpuError::QuotaExceeded)
    );
    assert_eq!(gpu.poll_ticket(b, first), Err(GpuError::PermissionDenied));
    gpu.render_session_offscreen(a, 8, 8).unwrap();
    assert_eq!(gpu.poll_ticket(a, first), Err(GpuError::InvalidHandle));
    assert_eq!(gpu.poll_ticket(a, other), Err(GpuError::PermissionDenied));
    assert_eq!(gpu.budget_stats().inflight_work, 1);
    let fresh = gpu.submit_commands_tracked(a, &commands).unwrap();
    assert!(fresh.0 > other.0);
    gpu.close_session(a);
    assert_eq!(gpu.poll_ticket(a, fresh), Err(GpuError::InvalidHandle));
    assert_eq!(gpu.poll_ticket(a, other), Err(GpuError::PermissionDenied));
    gpu.close_session(b);
    assert_eq!(gpu.budget_stats().inflight_work, 0);
}
