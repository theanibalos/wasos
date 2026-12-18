use wasos_protocol::{MAX_FRAME, WorkerError::*, WorkerReply};

#[test]
fn worker_reply() {
    for (outcome, vector) in [
        (Ok(-42), &[1, 0, 0, 4, 255, 255, 255, 214][..]),
        (Ok(i32::MIN), &[1, 0, 0, 4, 128, 0, 0, 0]),
        (Ok(i32::MAX), &[1, 0, 0, 4, 127, 255, 255, 255]),
        (Err(Unavailable), &[1, 1, 0, 0]),
        (Err(InvalidModule), &[1, 2, 0, 0]),
        (Err(Cancelled), &[1, 3, 0, 0]),
        (Err(OutOfFuel), &[1, 4, 0, 0]),
        (Err(ExecutionFailed), &[1, 5, 0, 0]),
    ] {
        let reply = WorkerReply(outcome);
        assert_eq!(reply.encode(&mut [0; MAX_FRAME]), vector);
        assert_eq!(WorkerReply::decode(vector), Some(reply));
    }
}

#[test]
fn malformed_worker_reply() {
    let valid = [1, 0, 0, 4, 0, 0, 0, 42];
    for end in 0..valid.len() {
        assert_eq!(WorkerReply::decode(&valid[..end]), None);
    }
    for bad in [
        &[2, 1, 0, 0][..],
        &[1, 6, 0, 0],
        &[1, 255, 0, 0],
        &[1, 0, 0, 0],
        &[1, 0, 0, 3, 0, 0, 0],
        &[1, 1, 0, 1, 0],
        &[1, 5, 0, 4, 0, 0, 0, 42],
        &[1, 1, 0, 0, 1, 2, 0, 0],
        &[1, 0, 255, 255],
    ] {
        assert_eq!(WorkerReply::decode(bad), None);
    }
}
