use wasos_protocol::{BlockCompressionCodec, BlockCompressionLimits, BlockError};

pub const BLOCK_FRAME_HEADER_LEN: usize = 9;

const MIN_MATCH: usize = 4;
const LAST_LITERALS: usize = 5;
const MFLIMIT: usize = 12;
const MAX_DISTANCE: usize = 65535;
const HASH_BITS: usize = 12;
const HASH_SIZE: usize = 1 << HASH_BITS;

fn hash4(src: &[u8], pos: usize) -> usize {
    let v = u32::from_le_bytes([src[pos], src[pos + 1], src[pos + 2], src[pos + 3]]);
    (v.wrapping_mul(2_654_435_761) >> (32 - HASH_BITS)) as usize
}

fn extra_len_bytes(len: usize) -> usize {
    if len < 15 { 0 } else { (len - 15) / 255 + 1 }
}

fn push_extra_len(out: &mut Vec<u8>, mut extra: usize) {
    while extra >= 255 {
        out.push(255);
        extra -= 255;
    }
    out.push(extra as u8);
}

fn emit_literals_only(out: &mut Vec<u8>, lits: &[u8]) {
    let lit_len = lits.len();
    let head = lit_len.min(15) as u8;
    out.push(head << 4);
    if lit_len >= 15 {
        push_extra_len(out, lit_len - 15);
    }
    out.extend_from_slice(lits);
}

fn lz4_compress_block(src: &[u8], min_out_len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len().min(4096));
    if src.len() < MFLIMIT {
        emit_literals_only(&mut out, src);
        return out;
    }

    let mut table = vec![0u32; HASH_SIZE];
    let match_limit = src.len().saturating_sub(LAST_LITERALS);
    let mut anchor = 0usize;
    let mut pos = 0usize;

    while pos + MFLIMIT <= src.len() {
        let h = hash4(src, pos);
        let candidate = table[h] as usize;
        table[h] = pos as u32;

        if pos > candidate
            && pos - candidate <= MAX_DISTANCE
            && src[candidate..candidate + 4] == src[pos..pos + 4]
        {
            let mut match_len = MIN_MATCH;
            while pos + match_len < match_limit
                && src[candidate + match_len] == src[pos + match_len]
            {
                match_len += 1;
            }

            let lit_len = pos - anchor;
            if min_out_len > 0 {
                let base_after_lits = out.len() + 1 + extra_len_bytes(lit_len) + lit_len + 2;
                let floor_before_match = base_after_lits + 1 + (src.len() - pos);
                if floor_before_match <= min_out_len {
                    break;
                }
                let slack = floor_before_match - min_out_len;
                match_len = match_len.min(slack);
                if match_len < MIN_MATCH {
                    break;
                }
            }

            let lit_nibble = lit_len.min(15) as u8;
            let match_adj = match_len - MIN_MATCH;
            let match_nibble = match_adj.min(15) as u8;
            out.push((lit_nibble << 4) | match_nibble);
            if lit_len >= 15 {
                push_extra_len(&mut out, lit_len - 15);
            }
            out.extend_from_slice(&src[anchor..pos]);
            let offset = (pos - candidate) as u16;
            out.extend_from_slice(&offset.to_le_bytes());
            if match_adj >= 15 {
                push_extra_len(&mut out, match_adj - 15);
            }

            pos += match_len;
            anchor = pos;
        } else {
            pos += 1;
        }
    }

    if anchor < src.len() {
        emit_literals_only(&mut out, &src[anchor..]);
    }
    out
}

fn lz4_decompress_exact(src: &[u8], expected_len: usize) -> Result<Vec<u8>, BlockError> {
    if expected_len == 0 {
        return if src.is_empty() {
            Ok(Vec::new())
        } else {
            Err(BlockError::SizeMismatch)
        };
    }
    if src.is_empty() {
        return Err(BlockError::SizeMismatch);
    }

    let mut out = Vec::with_capacity(expected_len);
    let mut pos = 0usize;

    while pos < src.len() {
        if out.len() == expected_len {
            return Err(BlockError::SizeMismatch);
        }

        let token = src[pos];
        pos += 1;

        let mut lit_len = (token >> 4) as usize;
        if lit_len == 15 {
            loop {
                if pos >= src.len() {
                    return Err(BlockError::SizeMismatch);
                }
                let b = src[pos];
                pos += 1;
                lit_len = lit_len
                    .checked_add(b as usize)
                    .ok_or(BlockError::QuotaExceeded)?;
                if out
                    .len()
                    .checked_add(lit_len)
                    .ok_or(BlockError::QuotaExceeded)?
                    > expected_len
                {
                    return Err(BlockError::QuotaExceeded);
                }
                if b != 255 {
                    break;
                }
            }
        }

        if out
            .len()
            .checked_add(lit_len)
            .ok_or(BlockError::QuotaExceeded)?
            > expected_len
        {
            return Err(BlockError::QuotaExceeded);
        }
        let lit_end = pos.checked_add(lit_len).ok_or(BlockError::SizeMismatch)?;
        if lit_end > src.len() {
            return Err(BlockError::SizeMismatch);
        }
        out.extend_from_slice(&src[pos..lit_end]);
        pos = lit_end;

        if pos == src.len() {
            if (token & 0x0F) != 0 {
                return Err(BlockError::SizeMismatch);
            }
            break;
        }

        if pos + 2 > src.len() {
            return Err(BlockError::SizeMismatch);
        }
        let offset = u16::from_le_bytes([src[pos], src[pos + 1]]) as usize;
        pos += 2;
        if offset == 0 || offset > out.len() {
            return Err(BlockError::HashMismatch);
        }

        let mut match_len = (token & 0x0F) as usize;
        if match_len == 15 {
            loop {
                if pos >= src.len() {
                    return Err(BlockError::SizeMismatch);
                }
                let b = src[pos];
                pos += 1;
                match_len = match_len
                    .checked_add(b as usize)
                    .ok_or(BlockError::QuotaExceeded)?;
                let total_match = match_len
                    .checked_add(MIN_MATCH)
                    .ok_or(BlockError::QuotaExceeded)?;
                if out
                    .len()
                    .checked_add(total_match)
                    .ok_or(BlockError::QuotaExceeded)?
                    > expected_len
                {
                    return Err(BlockError::QuotaExceeded);
                }
                if b != 255 {
                    break;
                }
            }
        }

        let total_match = match_len
            .checked_add(MIN_MATCH)
            .ok_or(BlockError::QuotaExceeded)?;
        if out
            .len()
            .checked_add(total_match)
            .ok_or(BlockError::QuotaExceeded)?
            > expected_len
        {
            return Err(BlockError::QuotaExceeded);
        }

        let mut copy_from = out.len() - offset;
        for _ in 0..total_match {
            let byte = out[copy_from];
            out.push(byte);
            copy_from += 1;
        }
    }

    if out.len() != expected_len {
        return Err(BlockError::SizeMismatch);
    }
    Ok(out)
}

pub fn encode_block_frame(
    raw_proof: &[u8],
    limits: BlockCompressionLimits,
) -> Result<(Vec<u8>, BlockCompressionCodec), BlockError> {
    let limits = BlockCompressionLimits::new(
        limits.max_compressed_bytes,
        limits.max_uncompressed_bytes,
        limits.max_expansion_ratio,
    )?;
    if raw_proof.is_empty() {
        return Err(BlockError::InvalidRange);
    }
    if raw_proof.len() > limits.max_uncompressed_bytes {
        return Err(BlockError::QuotaExceeded);
    }

    let min_lz4 = raw_proof.len().div_ceil(limits.max_expansion_ratio);
    let lz4 = lz4_compress_block(raw_proof, min_lz4);
    let use_lz4 = !lz4.is_empty()
        && lz4.len() < raw_proof.len()
        && raw_proof.len() <= lz4.len().saturating_mul(limits.max_expansion_ratio)
        && BLOCK_FRAME_HEADER_LEN.saturating_add(lz4.len()) <= limits.max_compressed_bytes;

    let (codec, payload): (BlockCompressionCodec, &[u8]) = if use_lz4 {
        (BlockCompressionCodec::Lz4, &lz4)
    } else {
        if BLOCK_FRAME_HEADER_LEN.saturating_add(raw_proof.len()) > limits.max_compressed_bytes {
            return Err(BlockError::QuotaExceeded);
        }
        (BlockCompressionCodec::Raw, raw_proof)
    };

    let mut frame = Vec::with_capacity(BLOCK_FRAME_HEADER_LEN + payload.len());
    frame.push(codec as u8);
    frame.extend_from_slice(&(raw_proof.len() as u32).to_le_bytes());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(payload);
    Ok((frame, codec))
}

pub fn decode_block_frame(
    wire: &[u8],
    expected_raw_len: usize,
    limits: BlockCompressionLimits,
) -> Result<Vec<u8>, BlockError> {
    let limits = BlockCompressionLimits::new(
        limits.max_compressed_bytes,
        limits.max_uncompressed_bytes,
        limits.max_expansion_ratio,
    )?;
    if wire.len() > limits.max_compressed_bytes {
        return Err(BlockError::QuotaExceeded);
    }
    if expected_raw_len == 0 {
        return Err(BlockError::InvalidRange);
    }
    if expected_raw_len > limits.max_uncompressed_bytes {
        return Err(BlockError::QuotaExceeded);
    }
    if wire.len() < BLOCK_FRAME_HEADER_LEN {
        return Err(BlockError::SizeMismatch);
    }

    let codec = BlockCompressionCodec::from_u8(wire[0]).ok_or(BlockError::HashMismatch)?;
    let declared_uncompressed = u32::from_le_bytes(wire[1..5].try_into().unwrap()) as usize;
    let declared_payload = u32::from_le_bytes(wire[5..9].try_into().unwrap()) as usize;

    if declared_uncompressed > limits.max_uncompressed_bytes {
        return Err(BlockError::QuotaExceeded);
    }
    if declared_uncompressed != expected_raw_len {
        return Err(BlockError::SizeMismatch);
    }
    let expected_wire_len = BLOCK_FRAME_HEADER_LEN
        .checked_add(declared_payload)
        .ok_or(BlockError::SizeMismatch)?;
    if wire.len() != expected_wire_len {
        return Err(BlockError::SizeMismatch);
    }

    let payload = &wire[BLOCK_FRAME_HEADER_LEN..];
    match codec {
        BlockCompressionCodec::Raw => {
            if payload.len() != expected_raw_len {
                return Err(BlockError::SizeMismatch);
            }
            Ok(payload.to_vec())
        }
        BlockCompressionCodec::Lz4 => {
            if payload.is_empty() {
                return Err(BlockError::SizeMismatch);
            }
            if expected_raw_len > payload.len().saturating_mul(limits.max_expansion_ratio) {
                return Err(BlockError::QuotaExceeded);
            }
            lz4_decompress_exact(payload, expected_raw_len)
        }
    }
}
