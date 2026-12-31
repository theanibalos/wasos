use std::time::{Duration, Instant};
use wasos_kernel::{Kernel, Limits};
use wasos_protocol::{Frame, MAX_FRAME, Provider, Scope, SendError};

const STUB_PROVIDER_ID: u64 = 99;
const NOTICE_KIND: u8 = 7;
const NOTICE_SCOPE: Scope = Scope {
    provider: STUB_PROVIDER_ID,
    operation: 1,
    resource: 42,
};
const TTL: Duration = Duration::from_secs(60);

struct StubProvider(u64);

impl Provider for StubProvider {
    fn id(&self) -> u64 {
        self.0
    }
}

fn encode_notice(payload: &[u8], buf: &mut [u8; MAX_FRAME]) -> Vec<u8> {
    Frame {
        kind: NOTICE_KIND,
        payload,
    }
    .encode(buf)
    .expect("valid typed notice frame")
    .to_vec()
}

#[test]
fn notice_recipient_only() {
    let now = Instant::now();
    let mut kernel = Kernel::with_limits(Limits {
        per_sender: 2,
        per_receiver: 2,
        total: 2,
    });
    kernel.register(StubProvider(STUB_PROVIDER_ID)).unwrap();
    let provider_port = kernel
        .provider_port(STUB_PROVIDER_ID)
        .expect("provider port must exist");

    let mut session_a = kernel.open_session_with_clock(|| now).unwrap();
    let session_b = kernel.open_session_with_clock(|| now).unwrap();

    let token_a = kernel
        .grant(&mut session_a, NOTICE_SCOPE, TTL)
        .expect("grant on session_a");

    let mut buf = [0u8; MAX_FRAME];
    let bytes = encode_notice(b"notice-for-a", &mut buf);

    // Enqueue two notices for session_a: one to verify dispatch rejection on
    // session_b (dispatch consumes Pending), and one to verify ReplySlot binding.
    let req_rejected = kernel
        .try_send(&session_a, token_a, NOTICE_SCOPE, &bytes)
        .expect("first enqueue for session_a");
    let req_delivered = kernel
        .try_send(&session_a, token_a, NOTICE_SCOPE, &bytes)
        .expect("second enqueue for session_a");
    assert_ne!(req_rejected, req_delivered);

    // session_b cannot reuse session_a's token to enqueue a notice.
    assert_eq!(
        kernel.try_send(&session_b, token_a, NOTICE_SCOPE, &bytes),
        Err(SendError::Denied)
    );

    // Dispatch rejects a non-recipient session even for an already queued frame.
    let pending_for_wrong_recipient = kernel.pop_pending().expect("first pending notice");
    assert_eq!(pending_for_wrong_recipient.sender(), session_a.id());
    assert!(pending_for_wrong_recipient.dispatch(&session_b).is_none());

    // Dispatch succeeds for the rightful recipient.
    let pending_for_a = kernel.pop_pending().expect("second pending notice");
    assert_eq!(pending_for_a.sender(), session_a.id());
    let (mut slot, dispatched_bytes) = pending_for_a
        .dispatch(&session_a)
        .expect("dispatch to session_a");
    assert_eq!(&*dispatched_bytes, bytes.as_slice());

    let (req_id, scope) = slot.route().expect("active reply slot route");
    assert_eq!(req_id, req_delivered);
    assert_eq!(scope, NOTICE_SCOPE);

    // Completing the slot against session_b must fail with zero callback side effects.
    let mut wrong_delivered = false;
    assert!(!slot.complete(
        &session_b,
        &provider_port,
        req_id,
        &bytes,
        |_sid, _frame| {
            wrong_delivered = true;
        },
    ));
    assert!(!wrong_delivered);

    // Completing against session_a delivers exactly once.
    let mut delivered = Vec::new();
    assert!(
        slot.complete(&session_a, &provider_port, req_id, &bytes, |sid, frame| {
            delivered.push((sid, frame.kind, frame.payload.to_vec()));
        },)
    );
    assert_eq!(
        delivered,
        vec![(session_a.id(), NOTICE_KIND, b"notice-for-a".to_vec())]
    );

    // ReplySlot is single-use: a second completion fails with no additional delivery.
    assert!(
        !slot.complete(&session_a, &provider_port, req_id, &bytes, |sid, frame| {
            delivered.push((sid, frame.kind, frame.payload.to_vec()));
        },)
    );
    assert_eq!(delivered.len(), 1);
}

#[test]
fn notice_full_queue_revoke() {
    let now = Instant::now();
    let mut kernel = Kernel::with_limits(Limits {
        per_sender: 1,
        per_receiver: 1,
        total: 1,
    });
    kernel.register(StubProvider(STUB_PROVIDER_ID)).unwrap();

    let mut session_a = kernel.open_session_with_clock(|| now).unwrap();
    let token_a = kernel
        .grant(&mut session_a, NOTICE_SCOPE, TTL)
        .expect("grant on session_a");

    let mut buf = [0u8; MAX_FRAME];
    let bytes = encode_notice(b"queued-before-revoke", &mut buf);

    kernel
        .try_send(&session_a, token_a, NOTICE_SCOPE, &bytes)
        .expect("fill queue to capacity");
    assert_eq!(
        kernel.try_send(&session_a, token_a, NOTICE_SCOPE, &bytes),
        Err(SendError::Full)
    );

    // Revocation is synchronous and does not depend on queue capacity.
    session_a.revoke(token_a);
    assert!(!session_a.authorizes(Some(token_a), NOTICE_SCOPE));

    // The frame queued prior to revocation is denied at dispatch time.
    let pending = kernel.pop_pending().expect("previously queued frame");
    assert!(pending.dispatch(&session_a).is_none());

    // Subsequent sends with the revoked token are Denied, not Full or Ok.
    assert_eq!(
        kernel.try_send(&session_a, token_a, NOTICE_SCOPE, &bytes),
        Err(SendError::Denied)
    );
}
