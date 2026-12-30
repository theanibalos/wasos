#![cfg(debug_assertions)]
use wasos_gpu::ProcessGpuService;
use wasos_protocol::{GpuBridge, GpuBufferUsage, GpuExecutionBudget, GpuLimits, SessionId};

fn service() -> ProcessGpuService {
    ProcessGpuService::new(
        env!("CARGO_BIN_EXE_wasos-gpu-child").into(),
        vec!["--gpu-child".into()],
        GpuLimits::default(),
        GpuExecutionBudget::default(),
    )
    .unwrap()
}

#[test]
fn reply_stats_payload_and_latency() {
    let mut gpu = service();
    let owner = SessionId(1);
    let handle = gpu
        .create_buffer(owner, GpuBufferUsage::Storage, 64)
        .unwrap();
    gpu.write_buffer(owner, handle, 0, &[7; 64]).unwrap();
    assert!(ProcessGpuService::sample_replies(true).is_none());
    assert_eq!(gpu.read_buffer(owner, handle, 0, 64).unwrap(), [7; 64]);
    let stats = ProcessGpuService::sample_replies(false).unwrap();
    assert_eq!((stats.replies, stats.bytes, stats.errors), (1, 64, 0));
    assert!(!stats.max_latency.is_zero());
}

#[test]
fn reply_stats_rejection_and_isolation_attack() {
    let mut gpu = service();
    let owner = SessionId(1);
    let handle = gpu
        .create_buffer(owner, GpuBufferUsage::Vertex, 64)
        .unwrap();
    ProcessGpuService::sample_replies(true);
    assert!(gpu.read_buffer(SessionId(2), handle, 0, 64).is_err());
    assert_eq!(ProcessGpuService::sample_replies(true).unwrap().replies, 0);
    assert!(gpu.read_buffer(owner, handle, 0, 64).is_err());
    let stats = ProcessGpuService::sample_replies(false).unwrap();
    assert_eq!((stats.replies, stats.bytes, stats.errors), (1, 1, 1));
    assert!(ProcessGpuService::sample_replies(false).is_none());
}
