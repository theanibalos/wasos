use std::sync::Arc;
use wasos_kernel::Kernel;
use wasos_protocol::{DuplicateProvider, Provider};

struct Stub(Arc<u64>);

impl Provider for Stub {
    fn id(&self) -> u64 {
        *self.0
    }
}

#[test]
fn duplicate_provider() {
    let mut kernel = Kernel::default();
    let original = Arc::new(7);
    kernel.register(Stub(original.clone())).unwrap();
    assert_eq!(
        kernel.register(Stub(Arc::new(7))),
        Err(DuplicateProvider(7))
    );
    assert_eq!(kernel.provider_count(), 1);
    assert_eq!(Arc::strong_count(&original), 2);
}

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};
use wasos_kernel::Limits;
use wasos_protocol::{Scope, SendError};

struct Tracked(Rc<Cell<usize>>);
impl Provider for Tracked {
    fn id(&self) -> u64 {
        7
    }
    fn stop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}

#[test]
fn provider_restart() {
    let mut k = Kernel::default();
    let first = Rc::new(Cell::new(0));
    let second = Rc::new(Cell::new(0));
    k.register(Tracked(first.clone())).unwrap();
    assert!(k.unregister(7));
    assert!(!k.unregister(7));
    assert_eq!(first.get(), 1);
    k.register(Tracked(second.clone())).unwrap();
    assert_eq!(second.get(), 0);
    assert!(k.unregister(7));
    assert_eq!((first.get(), second.get()), (1, 1));
}

#[test]
fn stale_provider() {
    let mut k = Kernel::with_limits(Limits {
        total: 2,
        per_sender: 2,
        per_receiver: 2,
    });
    let now = Instant::now();
    let mut p = k.open_session_with_clock(|| now).unwrap();
    let scope = Scope {
        provider: 7,
        operation: 1,
        resource: 2,
    };
    let other = Scope {
        provider: 8,
        ..scope
    };
    let ttl = Duration::from_secs(1);
    let bytes = &[1, 1, 0, 0];
    k.register(Stub(Arc::new(7))).unwrap();
    k.register(Stub(Arc::new(8))).unwrap();
    let old = k.provider_port(7).unwrap();
    let t = k.grant(&mut p, scope, ttl).unwrap();
    let good = k.grant(&mut p, other, ttl).unwrap();
    let id = k.try_send(&p, t, scope, bytes).unwrap();
    let (mut reply, _) = k.pop_pending().unwrap().dispatch(&p).unwrap();
    k.try_send(&p, t, scope, bytes).unwrap();
    let pending = k.pop_pending().unwrap();
    k.try_send(&p, t, scope, bytes).unwrap();
    k.try_send(&p, good, other, bytes).unwrap();

    assert!(k.unregister(7));
    assert!(k.grant(&mut p, scope, ttl).is_none());
    assert_eq!(k.try_send(&p, t, scope, bytes), Err(SendError::Unavailable));
    k.register(Stub(Arc::new(7))).unwrap();
    let new = k.provider_port(7).unwrap();
    let fresh = k.grant(&mut p, scope, ttl).unwrap();
    assert!(!p.authorizes(Some(t), scope));
    assert_eq!(k.try_send(&p, t, scope, bytes), Err(SendError::Denied));
    assert!(pending.dispatch(&p).is_none());
    assert!(!reply.complete(&p, &old, id, bytes, |_, _| panic!()));
    assert!(!reply.complete(&p, &new, id, bytes, |_, _| panic!()));
    let next = k.try_send(&p, fresh, scope, bytes).unwrap();
    let (survivor, _) = k.pop_pending().unwrap().dispatch(&p).unwrap();
    assert_eq!(survivor.route().unwrap().1, other);
    let (mut current, _) = k.pop_pending().unwrap().dispatch(&p).unwrap();
    assert!(!current.complete(&p, &old, next, bytes, |_, _| panic!()));
    assert!(current.complete(&p, &new, next, bytes, |_, _| {}));
    assert!(k.pop_pending().is_none());
}
