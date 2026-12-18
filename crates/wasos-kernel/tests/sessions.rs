use wasos_kernel::Kernel;
use wasos_protocol::{Frame, MAX_FRAME};

#[test]
fn distinct_sessions() {
    let mut kernel = Kernel::default();
    let a = kernel.open_session().unwrap();
    let b = kernel.open_session().unwrap();
    assert_ne!(a.id(), b.id());
}

#[test]
fn forged_sender() {
    let mut kernel = Kernel::default();
    let attacker = kernel.open_session().unwrap();
    let victim = kernel.open_session().unwrap();
    let claimed = victim.id().0.to_be_bytes();
    let frame = Frame {
        kind: 1,
        payload: &claimed,
    };
    let mut buffer = [0; MAX_FRAME];
    let bytes = frame.encode(&mut buffer).unwrap();

    // Los mismos bytes deben conservar la identidad del puerto de entrada.
    let (sender, received) = attacker.receive(bytes).unwrap();
    assert_ne!(sender, victim.id());
    assert_eq!(sender, attacker.id());
    assert_eq!(received, frame);
    assert_eq!(victim.receive(bytes).unwrap().0, victim.id());
}
