use wasos_blocks::{BlockReader, StaticIndex, publish_bao};
use wasos_protocol::{NetUrl, SessionId};

fn url(path: &str) -> NetUrl {
    NetUrl::parse_https(path).unwrap()
}

#[test]
fn static_bao_ranges() {
    let resource = url("https://assets.test/scene.bao");
    let source: Vec<u8> = (0..700_000).map(|i| (i % 251) as u8).collect();
    for size in [1, 1024, 65535, 65536, 65537, 131072, 197632, 700000] {
        let data = &source[..size];
        let mut pack = vec![];
        let (header, root) = publish_bao(&resource, data, &mut pack).unwrap();
        assert_eq!(header.len(), 80);
        assert_eq!(root, bao::encode::encode(data).1);
        let index = StaticIndex::open(&header, &resource, root, size as u64).unwrap();
        assert_eq!(index.pack_size(), pack.len() as u64);
        let mut reader = BlockReader::new();
        let mut offset = 0;
        for (i, chunk) in data.chunks(65536).enumerate() {
            let at = i as u64 * 65536;
            let wire = index.proof_range(at).unwrap();
            assert_eq!(wire.start, offset);
            assert_eq!(
                index.proof_range(at + chunk.len() as u64 - 1).unwrap(),
                wire
            );
            let proof = &pack[wire.start as usize..=wire.end as usize];
            assert_eq!(
                index.verify(&mut reader, SessionId(1), at, proof).unwrap(),
                chunk
            );
            offset = wire.end + 1;
        }
        assert_eq!(offset, index.pack_size());
        assert_eq!(reader.total_bytes(), size);
        assert!(index.proof_range(size as u64).is_err());
    }
}

#[test]
fn static_bao_untrusted_index() {
    let resource = url("https://assets.test/a");
    let mut pack = vec![];
    let data: Vec<u8> = (0..131072).map(|i| (i % 251) as u8).collect();
    let (header, root) = publish_bao(&resource, &data, &mut pack).unwrap();
    let size = data.len() as u64;
    for other in [
        "https://evil.test/a",
        "https://assets.test/b",
        "https://assets.test:444/a",
        "https://assets.test/a?x",
    ] {
        assert!(StaticIndex::open(&header, &url(other), root, size).is_err());
    }
    for i in 0..80 {
        let mut bad = header;
        bad[i] ^= 1;
        assert!(StaticIndex::open(&bad, &resource, root, size).is_err());
    }
    for invalid in [0, size - 1, (1u64 << 32) + 1, u64::MAX] {
        assert!(StaticIndex::open(&header, &resource, root, invalid).is_err());
    }
    assert!(StaticIndex::open(&header[..79], &resource, root, size).is_err());
    assert!(StaticIndex::open(&[&header[..], &[0]].concat(), &resource, root, size).is_err());
    assert!(StaticIndex::open(&header, &resource, bao::Hash::from([0; 32]), size).is_err());
    assert!(publish_bao(&resource, &[], &mut vec![]).is_err());
    let index = StaticIndex::open(&header, &resource, root, size).unwrap();
    let mut reader = BlockReader::new();
    let first = &pack[..index.proof_range(0).unwrap().len() as usize];
    for at in [65536, u64::MAX] {
        assert!(index.verify(&mut reader, SessionId(1), at, first).is_err());
    }
    assert!(
        index
            .verify(&mut reader, SessionId(1), 0, &first[1..])
            .is_err()
    );
    assert_eq!(reader.total_bytes(), 0);
}
