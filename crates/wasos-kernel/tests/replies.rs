use std::cell::Cell;
use std::time::{Duration, Instant};
use wasos_kernel::{Kernel, Limits};
use wasos_protocol::Scope;

const READ: Scope = Scope {
    provider: 7,
    operation: 2,
    resource: 5,
};
const FRAME: &[u8] = &[1, 1, 0, 1, 42];
const TTL: Duration = Duration::from_secs(1);

struct Stub(u64);
impl wasos_protocol::Provider for Stub {
    fn id(&self) -> u64 {
        self.0
    }
}

fn kernel() -> Kernel {
    let mut k = Kernel::with_limits(Limits {
        total: 2,
        per_sender: 2,
        per_receiver: 2,
    });
    k.register(Stub(7)).unwrap();
    k.register(Stub(8)).unwrap();
    k
}

#[test]
fn matching_reply() {
    let now = Instant::now();
    let mut k = kernel();
    let channel = k.provider_port(7).unwrap();
    let mut p = k.open_session_with_clock(|| now).unwrap();
    let t = k.grant(&mut p, READ, TTL).unwrap();
    let id = k.try_send(&p, t, READ, FRAME).unwrap();
    let pending = k.pop_pending().unwrap();
    assert_eq!(pending.sender(), p.id());
    let (mut slot, bytes) = pending.dispatch(&p).unwrap();
    assert_eq!(&*bytes, FRAME);
    assert_eq!(slot.route(), Some((id, READ)));
    let mut delivered = vec![];
    assert!(slot.complete(&p, &channel, id, FRAME, |owner, frame| {
        delivered.push((owner, frame.payload[0]))
    }));
    assert_eq!(delivered, [(p.id(), 42)]);
    assert_eq!(slot.route(), None);
}

#[test]
fn late_reply() {
    let now = Cell::new(Instant::now());
    let mut k = kernel();
    let channel = k.provider_port(7).unwrap();
    let mut p = k.open_session_with_clock(|| now.get()).unwrap();
    let other = k.open_session_with_clock(|| now.get()).unwrap();
    let t = k.grant(&mut p, READ, TTL).unwrap();
    let first = k.try_send(&p, t, READ, FRAME).unwrap();
    let second = k.try_send(&p, t, READ, FRAME).unwrap();
    let (mut a, _) = k.pop_pending().unwrap().dispatch(&p).unwrap();
    let (mut b, _) = k.pop_pending().unwrap().dispatch(&p).unwrap();
    let effects = Cell::new(0);
    let commit = |_, _: wasos_protocol::Frame<'_>| effects.set(effects.get() + 1);
    assert!(!a.complete(&p, &k.provider_port(8).unwrap(), first, FRAME, commit));
    assert!(!a.complete(&other, &channel, first, FRAME, commit));
    assert!(!a.complete(&p, &channel, second, FRAME, commit));
    assert!(!a.complete(&p, &channel, first, &[], commit));
    assert!(a.complete(&p, &channel, first, FRAME, commit));
    assert!(!a.complete(&p, &channel, first, FRAME, commit));

    k.try_send(&p, t, READ, FRAME).unwrap();
    p.revoke(t);
    let fresh = k.grant(&mut p, READ, TTL).unwrap();
    assert!(k.pop_pending().unwrap().dispatch(&p).is_none());
    assert!(!b.complete(&p, &channel, second, FRAME, commit));
    let third = k.try_send(&p, fresh, READ, FRAME).unwrap();
    let (mut c, _) = k.pop_pending().unwrap().dispatch(&p).unwrap();
    now.set(now.get() + TTL);
    assert!(!c.complete(&p, &channel, third, FRAME, commit));
    assert_eq!(effects.get(), 1);
}
