//! WASMAN01: UTF-8, campos separados por TAB y filas terminadas en LF.
//! Cabecera: versión, cantidad, título público. Filas: nombre, URL, raíz
//! BLAKE3 hexadecimal, bytes, URL del índice. Ningún campo concede autoridad.

use crate::{
    AppRoute, Blake3Hash, NavGeneration, NetUrl, VerifiedOrigin, sanitize_untrusted_label,
    shell::is_disallowed_format_or_control,
};

pub const MAX_MANIFEST_BYTES: usize = 16 * 1024;
pub const MAX_MANIFEST_RESOURCES: usize = 16;

#[derive(Debug, PartialEq, Eq)]
pub enum ManifestError {
    InvalidFormat,
    LimitExceeded,
    InvalidUrl,
    WrongOrigin,
    StaleNavigation,
}

#[derive(Debug)]
pub struct ManifestResource {
    pub name: String,
    pub url: NetUrl,
    /// Declaración pendiente de verificar contra el índice y los bloques.
    pub root_blake3: Blake3Hash,
    pub size: u64,
    pub index_url: NetUrl,
}

#[derive(Debug)]
pub struct ResourceManifest {
    origin: VerifiedOrigin,
    generation: NavGeneration,
    title: String,
    resources: Vec<ManifestResource>,
}

impl ResourceManifest {
    pub fn origin(&self) -> &VerifiedOrigin {
        &self.origin
    }
    pub fn generation(&self) -> NavGeneration {
        self.generation
    }
    pub fn title(&self) -> &str {
        &self.title
    }
    pub fn resources(&self) -> &[ManifestResource] {
        &self.resources
    }

    /// El host aporta el contexto de navegación. Analizar no inicia descargas.
    pub fn parse(
        bytes: &[u8],
        origin: VerifiedOrigin,
        generation: NavGeneration,
    ) -> Result<Self, ManifestError> {
        use ManifestError::{InvalidFormat, LimitExceeded};
        if bytes.len() > MAX_MANIFEST_BYTES {
            return Err(LimitExceeded);
        }
        let text = std::str::from_utf8(bytes).map_err(|_| InvalidFormat)?;
        let mut lines = text.strip_suffix('\n').ok_or(InvalidFormat)?.split('\n');
        let ["WASMAN01", count, title] = fields(lines.next().ok_or(InvalidFormat)?)? else {
            return Err(InvalidFormat);
        };
        let count = decimal(count)?;
        if !(1..=MAX_MANIFEST_RESOURCES as u64).contains(&count) {
            return Err(LimitExceeded);
        }
        if title.is_empty()
            || title.chars().any(is_disallowed_format_or_control)
            || sanitize_untrusted_label(title) != title
        {
            return Err(InvalidFormat);
        }
        let mut resources = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let [name, url, hash, size, index] = fields(lines.next().ok_or(InvalidFormat)?)?;
            if !(1..=64).contains(&name.len())
                || name.starts_with('.')
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
                || resources.iter().any(|r: &ManifestResource| r.name == name)
            {
                return Err(InvalidFormat);
            }
            let size = decimal(size)?;
            // Límite del recurso WASBAO02.
            if !(1..=1u64 << 32).contains(&size) {
                return Err(LimitExceeded);
            }
            resources.push(ManifestResource {
                name: name.into(),
                url: resolve(url, &origin)?,
                root_blake3: parse_root(hash)?,
                size,
                index_url: resolve(index, &origin)?,
            });
        }
        if lines.next().is_some() {
            return Err(InvalidFormat);
        }
        Ok(Self {
            origin,
            generation,
            title: title.into(),
            resources,
        })
    }
}

fn fields<const N: usize>(line: &str) -> Result<[&str; N], ManifestError> {
    let mut parts = line.split('\t');
    let mut fields = [""; N];
    for field in &mut fields {
        *field = parts.next().ok_or(ManifestError::InvalidFormat)?;
    }
    if parts.next().is_some() {
        return Err(ManifestError::InvalidFormat);
    }
    Ok(fields)
}

fn decimal(raw: &str) -> Result<u64, ManifestError> {
    if !raw.bytes().all(|b| b.is_ascii_digit()) || raw.starts_with('0') {
        return Err(ManifestError::InvalidFormat);
    }
    raw.parse().map_err(|_| ManifestError::InvalidFormat)
}

fn parse_root(raw: &str) -> Result<Blake3Hash, ManifestError> {
    if raw.len() != 64 || !raw.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f')) {
        return Err(ManifestError::InvalidFormat);
    }
    let mut root = [0; 32];
    for (i, byte) in root.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&raw[i * 2..i * 2 + 2], 16)
            .map_err(|_| ManifestError::InvalidFormat)?;
    }
    Ok(Blake3Hash(root))
}

fn resolve(raw: &str, origin: &VerifiedOrigin) -> Result<NetUrl, ManifestError> {
    use ManifestError::{InvalidUrl, WrongOrigin};
    if raw.contains(['?', '#', '%']) {
        return Err(InvalidUrl);
    }
    let absolute;
    let raw = if raw.starts_with('/') {
        absolute = format!("{}{raw}", origin.as_str());
        &absolute
    } else {
        raw
    };
    let url = NetUrl::parse_https_or_loopback_http(raw).map_err(|_| InvalidUrl)?;
    AppRoute::parse(url.path_and_query()).map_err(|_| InvalidUrl)?;
    let target = if url.is_plain_loopback() {
        VerifiedOrigin::http_loopback(url.host(), Some(url.port()))
    } else {
        VerifiedOrigin::https(url.host(), Some(url.port()))
    }
    .map_err(|_| InvalidUrl)?;
    if &target != origin {
        return Err(WrongOrigin);
    }
    Ok(url)
}
