mod wiring;

use std::time::{Duration, Instant};
use wasos_kernel::{Kernel, Limits};
use wasos_protocol::{Scope, SendError};

const READ: Scope = Scope {
    provider: 1,
    operation: 1,
    resource: 1,
};
const TEMP: Scope = Scope {
    provider: 2,
    ..READ
};
const FRAME: &[u8] = &[1, 1, 0, 1, 42];
const TTL: Duration = Duration::from_secs(1);

fn kernel() -> Kernel {
    Kernel::with_limits(Limits {
        per_sender: 4,
        per_receiver: 5,
        total: 5,
    })
}

#[test]
fn kernel_scenario() {
    let now = Instant::now();
    let mut k = kernel();
    let watch = wiring::attach(&mut k, READ.provider);
    let mut owner = k.open_session_with_clock(|| now).unwrap();
    let mut other = k.open_session_with_clock(|| now).unwrap();
    let token = k.grant(&mut owner, READ, TTL).unwrap();
    assert_eq!(
        k.try_send(&other, token, READ, FRAME),
        Err(SendError::Denied)
    );
    let id = k.try_send(&owner, token, READ, FRAME).unwrap();
    let (mut slot, bytes) = k.pop_pending().unwrap().dispatch(&owner).unwrap();
    let channel = k.provider_port(READ.provider).unwrap();
    let mut result = None;
    assert!(slot.complete(&owner, &channel, id, &bytes, |who, frame| {
        result = Some((who, frame.payload[0]));
    }));
    assert_eq!(result, Some((owner.id(), 42)));
    assert!(slot.route().is_none());
    k.close_session(&mut owner);
    k.close_session(&mut other);
    assert!(!owner.authorizes(Some(token), READ));
    assert!(other.receive(FRAME).is_err());
    assert!(k.unregister(READ.provider));
    assert!(watch.upgrade().is_none());
    assert_eq!(k.provider_count(), 0);
    assert!(k.pop_pending().is_none());
}

#[test]
fn kernel_churn() {
    let now = Instant::now();
    let mut k = kernel();
    let stable = wiring::attach(&mut k, READ.provider);
    let mut live = k.open_session_with_clock(|| now).unwrap();
    let token = k.grant(&mut live, READ, TTL).unwrap();
    let channel = k.provider_port(READ.provider).unwrap();
    let mut seed = 0x5741534fu32;
    let mut delivered = 0;
    for round in 1..=100 {
        let watch = wiring::attach(&mut k, TEMP.provider);
        let mut busy = k.open_session_with_clock(|| now).unwrap();
        let revoked = k.grant(&mut busy, TEMP, TTL).unwrap();
        let shared = k.grant(&mut busy, READ, TTL).unwrap();
        k.try_send(&busy, revoked, TEMP, FRAME).unwrap();
        k.try_send(&busy, shared, READ, FRAME).unwrap();
        k.try_send(&busy, revoked, TEMP, FRAME).unwrap();
        k.try_send(&busy, shared, READ, FRAME).unwrap();
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        for _ in 0..=seed >> 26 {
            assert_eq!(k.try_send(&busy, shared, READ, FRAME), Err(SendError::Full));
        }
        let bytes = [1, 1, 0, 1, round];
        let id = k.try_send(&live, token, READ, &bytes).unwrap();
        assert_eq!(k.try_send(&live, token, READ, FRAME), Err(SendError::Full));
        busy.revoke(revoked);
        assert!(k.pop_pending().unwrap().dispatch(&busy).is_none());
        let (mut reply, payload) = k.pop_pending().unwrap().dispatch(&live).unwrap();
        if seed & 1 == 0 {
            k.close_session(&mut busy);
            assert!(k.unregister(TEMP.provider));
        } else {
            assert!(k.unregister(TEMP.provider));
            k.close_session(&mut busy);
        }
        assert!(reply.complete(&live, &channel, id, &payload, |who, frame| {
            assert_eq!(who, live.id());
            assert_eq!(frame.payload, &[round]);
            delivered += 1;
        }));
        assert_eq!(delivered, round);
        assert!(reply.route().is_none());
        assert_eq!(busy.receive(FRAME), Err(SendError::Denied));
        assert!(!busy.authorizes(Some(shared), READ));
        assert!(watch.upgrade().is_none());
        assert_eq!(k.provider_count(), 1);
        assert!(k.pop_pending().is_none());
    }
    k.close_session(&mut live);
    assert!(!live.authorizes(Some(token), READ));
    assert!(k.unregister(READ.provider));
    assert!(stable.upgrade().is_none());
    assert_eq!(k.provider_count(), 0);
}
