use crate::BlockReader;
use crate::compress::{BLOCK_FRAME_HEADER_LEN, decode_block_frame, encode_block_frame};
use std::io::{self, Cursor, ErrorKind, Read, Write};
use wasos_protocol::{
    BLOCK_COMPRESSION_MAX_BYTES, Blake3Hash, BlockCompressionLimits, BlockError, ByteRange, NetUrl,
    SessionId, sha256,
};

pub(crate) const BLOCK: u64 = 65536;
const MAX_SIZE: u64 = 1 << 32;
const HEADER_V1_LEN: usize = 80;
const HEADER_V2_LEN: usize = 88;

fn url_identity_hash(url: &NetUrl) -> [u8; 32] {
    let identity = format!(
        "{}\0{}\0{}\0{}",
        url.is_plain_loopback(),
        url.host(),
        url.port(),
        url.path_and_query()
    );
    sha256(identity.as_bytes()).0
}

fn header(url: &NetUrl, root: bao::Hash, size: u64) -> [u8; HEADER_V1_LEN] {
    let mut bytes = [0; HEADER_V1_LEN];
    bytes[..8].copy_from_slice(b"WASBAO01");
    bytes[8..40].copy_from_slice(&url_identity_hash(url));
    bytes[40..72].copy_from_slice(root.as_bytes());
    bytes[72..80].copy_from_slice(&size.to_le_bytes());
    bytes
}

fn header_v2(url: &NetUrl, root: bao::Hash, size: u64, block_count: u32) -> [u8; HEADER_V2_LEN] {
    let mut bytes = [0; HEADER_V2_LEN];
    bytes[..8].copy_from_slice(b"WASBAO02");
    bytes[8..40].copy_from_slice(&url_identity_hash(url));
    bytes[40..72].copy_from_slice(root.as_bytes());
    bytes[72..80].copy_from_slice(&size.to_le_bytes());
    bytes[80..84].copy_from_slice(&block_count.to_le_bytes());
    bytes[84..88].copy_from_slice(&0u32.to_le_bytes());
    bytes
}

/// Escribe en un destino vacío las pruebas concatenadas para la URL indicada.
/// Publicar el índice devuelto solo después de cerrar correctamente el destino.
/// Comunicar raíz y longitud al host por un canal de confianza independiente.
pub fn publish_bao(
    url: &NetUrl,
    data: &[u8],
    mut output: impl Write,
) -> io::Result<([u8; 80], bao::Hash)> {
    let size = data.len() as u64;
    if !(1..=MAX_SIZE).contains(&size) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid resource size",
        ));
    }
    let (tree, root) = bao::encode::outboard(data);
    for start in (0..size).step_by(BLOCK as usize) {
        let mut extractor = bao::encode::SliceExtractor::new_outboard(
            Cursor::new(data),
            Cursor::new(&tree),
            start,
            (size - start).min(BLOCK),
        );
        io::copy(&mut extractor, &mut output)?;
    }
    output.flush()?;
    Ok((header(url, root, size), root))
}

/// Publica un paquete comprimido por bloque (`WASBAO02`) con los límites por defecto.
pub fn publish_bao_compressed(
    url: &NetUrl,
    data: &[u8],
    output: impl Write,
) -> io::Result<(Vec<u8>, bao::Hash)> {
    publish_bao_compressed_with_limits(url, data, BlockCompressionLimits::default(), output)
}

/// Publica un paquete comprimido por bloque (`WASBAO02`) con límites explícitos.
pub fn publish_bao_compressed_with_limits(
    url: &NetUrl,
    data: &[u8],
    limits: BlockCompressionLimits,
    mut output: impl Write,
) -> io::Result<(Vec<u8>, bao::Hash)> {
    let size = data.len() as u64;
    if !(1..=MAX_SIZE).contains(&size) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid resource size",
        ));
    }
    let limits = BlockCompressionLimits::new(
        limits.max_compressed_bytes,
        limits.max_uncompressed_bytes,
        limits.max_expansion_ratio,
    )
    .map_err(|_| io::Error::new(ErrorKind::InvalidInput, "invalid compression limits"))?;

    let (tree, root) = bao::encode::outboard(data);
    let block_count = size.div_ceil(BLOCK) as usize;
    let mut index = Vec::with_capacity(HEADER_V2_LEN + block_count * 4);
    index.extend_from_slice(&header_v2(url, root, size, block_count as u32));

    for start in (0..size).step_by(BLOCK as usize) {
        let mut extractor = bao::encode::SliceExtractor::new_outboard(
            Cursor::new(data),
            Cursor::new(&tree),
            start,
            (size - start).min(BLOCK),
        );
        let mut raw_proof = Vec::new();
        io::copy(&mut extractor, &mut raw_proof)?;
        let (frame, _) = encode_block_frame(&raw_proof, limits)
            .map_err(|err| io::Error::new(ErrorKind::InvalidInput, format!("{err:?}")))?;
        let wire_len = u32::try_from(frame.len())
            .map_err(|_| io::Error::new(ErrorKind::InvalidInput, "frame too large"))?;
        output.write_all(&frame)?;
        index.extend_from_slice(&wire_len.to_le_bytes());
    }
    output.flush()?;
    Ok((index, root))
}

/// Índice validado para una URL de paquete fijada previamente por el host.
pub struct StaticIndex {
    root: bao::Hash,
    size: u64,
    offsets: Vec<u64>,
    raw_proof_lens: Vec<u32>,
    compressed: bool,
}

// Cada subárbol izquierdo completo contiene una potencia de dos de bloques.
// Una prueba repite los ancestros y los nodos internos de su propio bloque.
fn append_raw_proof_lens(lens: &mut Vec<u32>, size: u64, depth: u64) {
    if size > BLOCK {
        let left = size.next_power_of_two() / 2;
        append_raw_proof_lens(lens, left, depth + 1);
        append_raw_proof_lens(lens, size - left, depth + 1);
    } else {
        let parents = depth + size.div_ceil(1024) - 1;
        let length = 8 + size + 64 * parents;
        lens.push(length as u32);
    }
}

fn compute_raw_proof_lens(size: u64) -> Vec<u32> {
    let mut lens = Vec::with_capacity(size.div_ceil(BLOCK) as usize);
    append_raw_proof_lens(&mut lens, size, 0);
    lens
}

impl StaticIndex {
    /// Ningún campo del índice recibido determina la autoridad o las reservas.
    pub fn open(
        bytes: &[u8],
        url: &NetUrl,
        root: bao::Hash,
        size: u64,
    ) -> Result<Self, BlockError> {
        if !(1..=MAX_SIZE).contains(&size) {
            return Err(BlockError::InvalidRange);
        }
        if bytes.starts_with(b"WASBAO01") {
            if bytes != header(url, root, size) {
                return Err(BlockError::HashMismatch);
            }
            let raw_proof_lens = compute_raw_proof_lens(size);
            let mut offsets: Vec<u64> = Vec::with_capacity(raw_proof_lens.len() + 1);
            offsets.push(0);
            for &len in &raw_proof_lens {
                let next = offsets
                    .last()
                    .unwrap()
                    .checked_add(len as u64)
                    .ok_or(BlockError::QuotaExceeded)?;
                offsets.push(next);
            }
            return Ok(Self {
                root,
                size,
                offsets,
                raw_proof_lens,
                compressed: false,
            });
        }
        if bytes.starts_with(b"WASBAO02") {
            let raw_proof_lens = compute_raw_proof_lens(size);
            let block_count = raw_proof_lens.len();
            let expected_index_len = HEADER_V2_LEN
                .checked_add(
                    block_count
                        .checked_mul(4)
                        .ok_or(BlockError::QuotaExceeded)?,
                )
                .ok_or(BlockError::QuotaExceeded)?;
            if bytes.len() != expected_index_len {
                return Err(BlockError::HashMismatch);
            }
            let block_count_u32 =
                u32::try_from(block_count).map_err(|_| BlockError::InvalidRange)?;
            if &bytes[..HEADER_V2_LEN] != header_v2(url, root, size, block_count_u32) {
                return Err(BlockError::HashMismatch);
            }
            let mut offsets: Vec<u64> = Vec::with_capacity(block_count + 1);
            offsets.push(0);
            for (i, &raw_len) in raw_proof_lens.iter().enumerate() {
                let off = HEADER_V2_LEN + i * 4;
                let wire_len = u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap()) as usize;
                let max_wire = BLOCK_FRAME_HEADER_LEN
                    .checked_add(raw_len as usize)
                    .ok_or(BlockError::QuotaExceeded)?;
                if wire_len < BLOCK_FRAME_HEADER_LEN
                    || wire_len > max_wire
                    || wire_len > BLOCK_COMPRESSION_MAX_BYTES
                {
                    return Err(BlockError::SizeMismatch);
                }
                let next = offsets
                    .last()
                    .unwrap()
                    .checked_add(wire_len as u64)
                    .ok_or(BlockError::QuotaExceeded)?;
                offsets.push(next);
            }
            return Ok(Self {
                root,
                size,
                offsets,
                raw_proof_lens,
                compressed: true,
            });
        }
        Err(BlockError::HashMismatch)
    }

    pub fn pack_size(&self) -> u64 {
        *self.offsets.last().unwrap()
    }

    pub fn root(&self) -> Blake3Hash {
        Blake3Hash(*self.root.as_bytes())
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn is_compressed(&self) -> bool {
        self.compressed
    }

    pub fn raw_proof_len(&self, block_index: u64) -> Result<usize, BlockError> {
        let start = block_index
            .checked_mul(BLOCK)
            .ok_or(BlockError::InvalidRange)?;
        if start >= self.size {
            return Err(BlockError::InvalidRange);
        }
        let i = usize::try_from(block_index).map_err(|_| BlockError::InvalidRange)?;
        self.raw_proof_lens
            .get(i)
            .map(|&len| len as usize)
            .ok_or(BlockError::InvalidRange)
    }

    /// Verifica un bloque completo de 64 KiB (o el último bloque parcial) sin tocar estado mutable.
    pub fn verify_block_bytes(
        &self,
        block_index: u64,
        proof: &[u8],
    ) -> Result<Vec<u8>, BlockError> {
        let start = block_index
            .checked_mul(BLOCK)
            .ok_or(BlockError::InvalidRange)?;
        if start >= self.size {
            return Err(BlockError::InvalidRange);
        }
        let expected_proof_len = self.raw_proof_len(block_index)?;
        if proof.len() != expected_proof_len {
            return Err(BlockError::SizeMismatch);
        }
        let len = (self.size - start).min(BLOCK) as usize;
        if proof.len() < len || !proof.starts_with(&self.size.to_le_bytes()) {
            return Err(BlockError::SizeMismatch);
        }
        let mut decoder = bao::decode::SliceDecoder::new(proof, &self.root, start, len as u64);
        let mut bytes = vec![0; len];
        decoder
            .read_exact(&mut bytes)
            .map_err(|err| match err.kind() {
                ErrorKind::UnexpectedEof => BlockError::SizeMismatch,
                _ => BlockError::HashMismatch,
            })?;
        if !decoder.into_inner().is_empty() {
            return Err(BlockError::SizeMismatch);
        }
        Ok(bytes)
    }

    /// Descomprime (si `WASBAO02`) con expansión limitada y verifica Bao antes de devolver bytes.
    /// Retorna `(bytes_del_bloque, prueba_bao_cruda_verificada)`.
    pub fn decode_and_verify_wire_block(
        &self,
        block_index: u64,
        wire: &[u8],
        limits: BlockCompressionLimits,
    ) -> Result<(Vec<u8>, Vec<u8>), BlockError> {
        let start = block_index
            .checked_mul(BLOCK)
            .ok_or(BlockError::InvalidRange)?;
        if wire.len() as u64 != self.proof_range(start)?.len() {
            return Err(BlockError::SizeMismatch);
        }
        if !self.compressed {
            let verified = self.verify_block_bytes(block_index, wire)?;
            return Ok((verified, wire.to_vec()));
        }
        let expected_raw_len = self.raw_proof_len(block_index)?;
        let raw_proof = decode_block_frame(wire, expected_raw_len, limits)?;
        let verified = self.verify_block_bytes(block_index, &raw_proof)?;
        Ok((verified, raw_proof))
    }

    /// Rango inclusivo del paquete que contiene el byte lógico solicitado.
    pub fn proof_range(&self, at: u64) -> Result<ByteRange, BlockError> {
        if at >= self.size {
            return Err(BlockError::InvalidRange);
        }
        let i = (at / BLOCK) as usize;
        ByteRange::new(self.offsets[i], self.offsets[i + 1] - 1)
    }

    /// Verifica y cobra el bloque completo, incluido el último bloque parcial.
    pub fn verify(
        &self,
        reader: &mut BlockReader,
        session: SessionId,
        at: u64,
        proof: &[u8],
    ) -> Result<Vec<u8>, BlockError> {
        if proof.len() as u64 != self.proof_range(at)?.len() {
            return Err(BlockError::SizeMismatch);
        }
        let block_idx = at / BLOCK;
        let start = block_idx * BLOCK;
        let range = ByteRange::new(start, (start + BLOCK).min(self.size) - 1)?;
        if !self.compressed {
            return reader.read_bao_slice(session, range, self.root, self.size, proof);
        }
        let _ = reader.check_budget(session, range)?;
        let expected_raw_len = self.raw_proof_len(block_idx)?;
        let raw_proof = decode_block_frame(proof, expected_raw_len, reader.compression_limits())?;
        reader.read_bao_slice(session, range, self.root, self.size, &raw_proof)
    }
}
