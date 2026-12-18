use std::cell::Cell;
use std::time::{Duration, Instant};
use wasos_kernel::Kernel;
use wasos_protocol::{Scope, Token};

struct Stub;
impl wasos_protocol::Provider for Stub {
    fn id(&self) -> u64 {
        1
    }
}
fn kernel() -> Kernel {
    let mut k = Kernel::default();
    k.register(Stub).unwrap();
    k
}

const TTL: Duration = Duration::from_secs(60);
const READ: Scope = Scope {
    provider: 1,
    operation: 2,
    resource: 3,
};

#[test]
fn scoped_grant() {
    let mut k = kernel();
    let mut port = k.open_session().unwrap();
    let token = k.grant(&mut port, READ, TTL).unwrap();
    assert!(port.authorizes(Some(token), READ));
}

#[test]
fn wrong_scope() {
    let mut k = kernel();
    let mut owner = k.open_session().unwrap();
    let mut other = k.open_session().unwrap();
    assert!(!owner.authorizes(Some(Token(1)), READ));
    let token = k.grant(&mut owner, READ, TTL).unwrap();
    let other_token = k.grant(&mut other, READ, TTL).unwrap();

    assert!(!owner.authorizes(None, READ));
    assert!(!owner.authorizes(Some(Token(0)), READ));
    assert!(!owner.authorizes(Some(Token(u64::MAX)), READ));
    assert!(!other.authorizes(Some(token), READ));
    assert!(!owner.authorizes(Some(other_token), READ));
    for changed in [
        Scope {
            provider: 9,
            ..READ
        },
        Scope {
            operation: 9,
            ..READ
        },
        Scope {
            resource: 9,
            ..READ
        },
    ] {
        assert!(!owner.authorizes(Some(token), changed), "{changed:?}");
    }
}

#[test]
fn grant_lifetime() {
    let start = Instant::now();
    let now = Cell::new(start);
    let mut k = kernel();
    let mut port = k.open_session_with_clock(|| now.get()).unwrap();
    let token = k.grant(&mut port, READ, TTL).unwrap();
    assert!(port.authorizes(Some(token), READ));
    now.set(start + TTL - Duration::from_nanos(1));
    assert!(port.authorizes(Some(token), READ));
}

#[test]
fn stale_grant() {
    let start = Instant::now();
    let now = Cell::new(start);
    let mut k = kernel();
    let mut port = k.open_session_with_clock(|| now.get()).unwrap();
    assert!(k.grant(&mut port, READ, Duration::ZERO).is_none());
    let expired = k.grant(&mut port, READ, TTL).unwrap();
    now.set(start + TTL);
    assert!(!port.authorizes(Some(expired), READ));

    let removed = k.grant(&mut port, READ, TTL).unwrap();
    assert!(port.authorizes(Some(removed), READ));
    port.revoke(removed);
    assert!(!port.authorizes(Some(removed), READ));
    let fresh = k.grant(&mut port, READ, TTL).unwrap();
    port.revoke(removed);
    assert!(!port.authorizes(Some(removed), READ));
    assert!(!port.authorizes(Some(expired), READ));
    assert!(port.authorizes(Some(fresh), READ));
}
