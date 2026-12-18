use wasos_protocol::{Frame, FrameError, MAX_FRAME};

const VECTOR: &[u8] = &[1, 7, 0, 2, 0xaa, 0xbb];

#[test]
fn frame_roundtrip() {
    let mut buffer = [0; MAX_FRAME];
    let frame = Frame {
        kind: 7,
        payload: &[0xaa, 0xbb],
    };
    assert_eq!(frame.encode(&mut buffer).unwrap(), VECTOR);
    assert_eq!(Frame::decode(VECTOR), Ok(frame));

    let payload = [42; 4092];
    let full = Frame {
        kind: 3,
        payload: &payload,
    };
    let bytes = full.encode(&mut buffer).unwrap();
    assert_eq!(bytes.len(), 4096);
    assert_eq!(&bytes[..4], &[1, 3, 0x0f, 0xfc]);
    assert_eq!(Frame::decode(bytes), Ok(full));
}

#[test]
fn malformed_frame() {
    use FrameError::*;
    for end in 0..VECTOR.len() {
        assert_eq!(Frame::decode(&VECTOR[..end]), Err(InvalidLength));
    }
    assert_eq!(Frame::decode(&[2, 7, 0, 0]), Err(UnsupportedVersion));
    assert_eq!(Frame::decode(&[1, 7, 0xff, 0xff]), Err(TooLarge));
    assert_eq!(Frame::decode(&[1, 7, 0, 0, 9]), Err(InvalidLength));

    let mut oversized = [0; 4097];
    oversized[..4].copy_from_slice(&[1, 7, 0x0f, 0xfd]);
    assert_eq!(Frame::decode(&oversized), Err(TooLarge));
    let frame = Frame {
        kind: 7,
        payload: &oversized[4..],
    };
    assert_eq!(frame.encode(&mut [0; MAX_FRAME]), Err(TooLarge));
}
