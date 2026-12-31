//! Detección de formatos de fuente multimedia. HLS permanece desactivado;
//! conservamos el análisis de listas sin acceso a red.
use wasos_protocol::MediaError;

/// Devuelve `true` si la ruta de la URL (ignorando `?query` y `#fragment`) termina en `.m3u8`.
pub fn is_hls_url(raw_url: &str) -> bool {
    let without_frag = raw_url.split('#').next().unwrap_or(raw_url);
    let path = without_frag.split('?').next().unwrap_or(without_frag);
    path.as_bytes()
        .last_chunk::<5>()
        .is_some_and(|s| s.eq_ignore_ascii_case(b".m3u8"))
}

/// Rechaza formatos de fuente no soportados (actualmente HLS `.m3u8`).
pub fn reject_unsupported_source_url(raw_url: &str) -> Result<(), MediaError> {
    if is_hls_url(raw_url) {
        return Err(MediaError::Unsupported);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const HLS_MAX_SEGMENTS: usize = 512;
    #[derive(Clone, Debug, PartialEq, Eq)]
    struct HlsSegmentRef {
        url: String,
        byte_range: Option<(u64, u64)>, // (offset, len)
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    enum ParsedPlaylist {
        Master {
            variants: Vec<(u64, String)>,
        },
        Media {
            init: Option<HlsSegmentRef>,
            segments: Vec<HlsSegmentRef>,
        },
    }

    fn resolve_url(base: &str, reference: &str) -> String {
        let r = reference.trim();
        if r.starts_with("http://") || r.starts_with("https://") {
            return r.to_owned();
        }
        let (scheme_rest, rest) = match base.split_once("://") {
            Some((s, r)) => (s, r),
            None => return r.to_owned(),
        };
        let authority_end = rest.find('/').unwrap_or(rest.len());
        let origin = format!("{scheme_rest}://{}", &rest[..authority_end]);
        if r.starts_with('/') {
            return format!("{origin}{r}");
        }
        let path_only = rest
            .get(authority_end..)
            .unwrap_or("/")
            .split('?')
            .next()
            .unwrap_or("/");
        let dir = match path_only.rfind('/') {
            Some(idx) => &path_only[..=idx],
            None => "/",
        };
        format!("{origin}{dir}{r}")
    }

    fn parse_attr_uri(line: &str) -> Option<String> {
        let idx = line.find("URI=")?;
        let rest = &line[idx + 4..];
        if let Some(after_quote) = rest.strip_prefix('"') {
            let end = after_quote.find('"')?;
            Some(after_quote[..end].to_owned())
        } else {
            let end = rest.find(',').unwrap_or(rest.len());
            Some(rest[..end].trim().to_owned())
        }
    }

    fn parse_byterange(spec: &str, prev_end: Option<u64>) -> Option<(u64, u64)> {
        let s = spec.trim();
        if let Some((len_s, off_s)) = s.split_once('@') {
            let len: u64 = len_s.trim().parse().ok()?;
            let off: u64 = off_s.trim().parse().ok()?;
            if len == 0 {
                return None;
            }
            Some((off, len))
        } else {
            let len: u64 = s.parse().ok()?;
            let off = prev_end?;
            if len == 0 {
                return None;
            }
            Some((off, len))
        }
    }

    fn parse_bandwidth(line: &str) -> u64 {
        for part in line.split(',') {
            let part = part.trim();
            if let Some(val) = part
                .strip_prefix("AVERAGE-BANDWIDTH=")
                .or_else(|| part.strip_prefix("BANDWIDTH="))
                && let Ok(bw) = val.trim().parse::<u64>()
            {
                return bw;
            }
        }
        0
    }

    fn parse_playlist(base_url: &str, body: &str) -> Result<ParsedPlaylist, MediaError> {
        let mut is_master = false;
        let mut pending_bw: Option<u64> = None;
        let mut variants: Vec<(u64, String)> = Vec::new();
        let mut init: Option<HlsSegmentRef> = None;
        let mut pending_range: Option<(u64, u64)> = None;
        let mut last_range_end: Option<u64> = None;
        let mut segments: Vec<HlsSegmentRef> = Vec::new();

        for raw_line in body.lines() {
            let line = raw_line.trim();
            if line.is_empty() {
                continue;
            }
            if let Some(rest) = line.strip_prefix("#EXT-X-STREAM-INF:") {
                is_master = true;
                pending_bw = Some(parse_bandwidth(rest));
                continue;
            }
            if let Some(rest) = line.strip_prefix("#EXT-X-MAP:") {
                if let Some(uri) = parse_attr_uri(rest) {
                    let byte_range = rest.find("BYTERANGE=").and_then(|i| {
                        let s = &rest[i + 10..];
                        let val = if let Some(q) = s.strip_prefix('"') {
                            q.split('"').next().unwrap_or("")
                        } else {
                            s.split(',').next().unwrap_or("")
                        };
                        parse_byterange(val, Some(0))
                    });
                    init = Some(HlsSegmentRef {
                        url: resolve_url(base_url, &uri),
                        byte_range,
                    });
                }
                continue;
            }
            if let Some(rest) = line.strip_prefix("#EXT-X-BYTERANGE:") {
                pending_range = parse_byterange(rest, last_range_end);
                continue;
            }
            if line.starts_with('#') {
                continue;
            }
            let resolved = resolve_url(base_url, line);
            if let Some(bw) = pending_bw.take() {
                variants.push((bw, resolved));
            } else {
                if segments.len() >= HLS_MAX_SEGMENTS {
                    return Err(MediaError::QuotaExceeded);
                }
                let br = pending_range.take();
                if let Some((off, len)) = br {
                    last_range_end = Some(off.saturating_add(len));
                }
                segments.push(HlsSegmentRef {
                    url: resolved,
                    byte_range: br,
                });
            }
        }

        if is_master {
            if variants.is_empty() {
                return Err(MediaError::InvalidConfig);
            }
            Ok(ParsedPlaylist::Master { variants })
        } else {
            if segments.is_empty() {
                return Err(MediaError::InvalidConfig);
            }
            Ok(ParsedPlaylist::Media { init, segments })
        }
    }

    #[test]
    fn hls_detects_m3u8_urls() {
        assert!(is_hls_url("https://example.com/video/master.m3u8"));
        assert!(is_hls_url("http://127.0.0.1:8080/live.M3U8?token=abc"));
        assert!(!is_hls_url("https://example.com/video.mp4"));
        assert!(!is_hls_url("https://example.com/video.mp4?ext=.m3u8"));
    }

    #[test]
    fn hls_parses_master_and_fmp4_media_playlists() {
        let master = "\
#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360
360p/index.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=2500000,RESOLUTION=1280x720
720p/index.m3u8
";
        let ParsedPlaylist::Master { variants } =
            parse_playlist("https://cdn.example.com/v/master.m3u8", master).unwrap()
        else {
            panic!("esperaba master playlist");
        };
        assert_eq!(variants.len(), 2);
        assert_eq!(variants[1].0, 2_500_000);
        assert_eq!(variants[1].1, "https://cdn.example.com/v/720p/index.m3u8");

        let media = "\
#EXTM3U
#EXT-X-VERSION:7
#EXT-X-MAP:URI=\"init.mp4\",BYTERANGE=\"1200@0\"
#EXTINF:4.0,
#EXT-X-BYTERANGE:5000@1200
main.mp4
#EXTINF:4.0,
#EXT-X-BYTERANGE:4800
main.mp4
";
        let ParsedPlaylist::Media { init, segments } =
            parse_playlist("https://cdn.example.com/v/720p/index.m3u8", media).unwrap()
        else {
            panic!("esperaba media playlist");
        };
        let init = init.unwrap();
        assert_eq!(init.url, "https://cdn.example.com/v/720p/init.mp4");
        assert_eq!(init.byte_range, Some((0, 1200)));
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].byte_range, Some((1200, 5000)));
        assert_eq!(segments[1].byte_range, Some((6200, 4800)));
    }
}
