use std::io::{Cursor, Read};
use wasos_blocks::BlockReader;
use wasos_protocol::{BlockError, BlockLimits, ByteRange, SessionId};

fn proof(encoded: &[u8], range: ByteRange) -> Vec<u8> {
    let mut bytes = Vec::new();
    bao::encode::SliceExtractor::new(Cursor::new(encoded), range.start, range.len())
        .read_to_end(&mut bytes)
        .unwrap();
    bytes
}

#[test]
fn bao_partial_range() {
    let data: Vec<u8> = (0..1_048_593).map(|i| (i % 251) as u8).collect();
    let (encoded, root) = bao::encode::encode(&data);
    let mut reader = BlockReader::new();
    let session = SessionId(1);
    let mut received = 0;
    for (start, end) in [(0, 0), (478_123, 481_456), (1_048_560, 1_048_592)] {
        let range = ByteRange::new(start, end).unwrap();
        let slice = proof(&encoded, range);
        received += slice.len();
        let bytes = reader
            .read_bao_slice(session, range, root, data.len() as u64, &slice)
            .unwrap();
        assert_eq!(bytes, data[start as usize..=end as usize]);
    }
    assert!(received < data.len() / 100);
    assert_eq!(reader.session_bytes(session), 3368);
    reader.close_session(session);
    assert_eq!(reader.total_bytes(), 0);
}

#[test]
fn bao_invalid_proof() {
    use BlockError::*;
    let data = vec![42; 65536];
    let (encoded, root) = bao::encode::encode(&data);
    let size = data.len() as u64;
    let range = ByteRange::new(2048, 6143).unwrap();
    let slice = proof(&encoded, range);
    let sid = SessionId(1);
    let mut reader = BlockReader::with_limits(BlockLimits::new(4096, 4096, 8192).unwrap()).unwrap();
    for index in [8, slice.len() - 1] {
        let mut bad = slice.clone();
        bad[index] ^= 1;
        assert_eq!(
            reader.read_bao_slice(sid, range, root, size, &bad),
            Err(HashMismatch)
        );
    }
    let mut extra = slice.clone();
    extra.push(0);
    assert_eq!(
        reader.read_bao_slice(sid, range, root, size, &extra),
        Err(SizeMismatch)
    );
    for n in [0, 7, slice.len() - 1] {
        assert_eq!(
            reader.read_bao_slice(sid, range, root, size, &slice[..n]),
            Err(SizeMismatch)
        );
    }
    assert_eq!(
        reader.read_bao_slice(sid, range, bao::Hash::from([0; 32]), size, &slice),
        Err(HashMismatch)
    );
    assert_eq!(
        reader.read_bao_slice(sid, range, root, size + 1, &slice),
        Err(SizeMismatch)
    );
    for bad in [
        ByteRange { start: 9, end: 8 },
        ByteRange {
            start: 0,
            end: u64::MAX,
        },
        ByteRange {
            start: size,
            end: size,
        },
    ] {
        assert_eq!(
            reader.read_bao_slice(sid, bad, root, size, &slice),
            Err(InvalidRange)
        );
    }
    assert_eq!(
        reader.read_bao_slice(sid, ByteRange::new(0, 4096).unwrap(), root, size, &[]),
        Err(QuotaExceeded)
    );
    assert_eq!(
        reader.read_bao_slice(sid, range, root, size, &data),
        Err(QuotaExceeded)
    );
    assert_eq!(reader.total_bytes(), 0);
    for (id, allowed) in [(1, true), (1, false), (2, true), (3, false)] {
        let result = reader.read_bao_slice(SessionId(id), range, root, size, &slice);
        if allowed {
            assert_eq!(result.unwrap(), vec![42; 4096]);
        } else {
            assert_eq!(result, Err(QuotaExceeded));
        }
    }
    assert_eq!(reader.total_bytes(), 8192);
    reader.close_session(sid);
    assert!(
        reader
            .read_bao_slice(SessionId(3), range, root, size, &slice)
            .is_ok()
    );
}
