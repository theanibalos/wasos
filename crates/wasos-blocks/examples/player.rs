//! Publicador local de muestras WASAV01. El navegador nunca recibe la ruta de entrada.
use std::{env, fs, io, path::Path, process::Command};
use wasos_blocks::publish_bao_compressed;
use wasos_protocol::NetUrl;

const VIDEO: usize = 64 * 64 * 3 / 2;
const AUDIO: usize = 1920 * 4;
const PART: usize = 275; // 11 s, menos de 4 MiB por generación.
const NAMES: [&str; 4] = ["player", "player2", "player3", "player4"];

fn main() -> io::Result<()> {
    let dir = Path::new("target/player-media");
    fs::create_dir_all(dir)?;
    let mut args = env::args_os().skip(1);
    let mut input = Command::new("ffmpeg");
    input.args(["-v", "error", "-nostdin", "-xerror"]);
    if let Some(path) = args.next() {
        let path = fs::canonicalize(path)?;
        if !path.is_file() || args.next().is_some() {
            return Err(io::Error::other("Se admite un único archivo MP4 local"));
        }
        input
            .args(["-protocol_whitelist", "file", "-f", "mov", "-i"])
            .arg(path);
    } else {
        input.args([
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=128x72:rate=25:duration=5",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=5",
        ]);
    }
    // Dos salidas acotadas en memoria. Nunca guardar las pistas sin comprimir en www.
    let decode = |options: &[&str]| -> io::Result<Vec<u8>> {
        let result = Command::new(input.get_program())
            .args(input.get_args())
            .args(["-t", "44"])
            .args(options)
            .arg("pipe:1")
            .output()?;
        if !result.status.success() {
            return Err(io::Error::other(
                String::from_utf8_lossy(&result.stderr).into_owned(),
            ));
        }
        Ok(result.stdout)
    };
    let video = decode(&[
        "-an",
        "-vf",
        "fps=25:round=up,scale=64:60:flags=lanczos:out_range=full,pad=64:64:0:2",
        "-pix_fmt",
        "yuv420p",
        "-f",
        "rawvideo",
    ])?;
    let mut audio = decode(&["-vn", "-ar", "48000", "-ac", "2", "-f", "s16le"])?;
    let count = video.len() / VIDEO;
    if count == 0
        || count > PART * NAMES.len()
        || !video.len().is_multiple_of(VIDEO)
        || audio.is_empty()
        || audio.len().abs_diff(count * AUDIO) > AUDIO * 2
    {
        return Err(io::Error::other(
            "Se requiere vídeo y audio sincronizados de hasta 44 segundos",
        ));
    }
    audio.resize(count * AUDIO, 0);
    for (i, name) in NAMES.iter().enumerate() {
        let start = i * PART;
        let end = (start + PART).min(count);
        if start >= end {
            for suffix in ["wasm.wasman", "idx", "bao"] {
                let path = dir.join(format!("{name}.{suffix}"));
                if path.try_exists()? {
                    fs::remove_file(path)?;
                }
            }
            continue;
        }
        let mut raw = b"WASAV01\0".to_vec();
        for field in [64u16, 64, (end - start) as u16, 40] {
            raw.extend_from_slice(&field.to_le_bytes());
        }
        for n in start..end {
            raw.extend_from_slice(&video[n * VIDEO..(n + 1) * VIDEO]);
            raw.extend_from_slice(&audio[n * AUDIO..(n + 1) * AUDIO]);
        }
        let url =
            NetUrl::parse_https_or_loopback_http(&format!("http://localhost:8080/{name}.bao"))
                .unwrap();
        let mut pack = Vec::new();
        let (index, root) = publish_bao_compressed(&url, &raw, &mut pack)?;
        let hash: String = root.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
        let manifest = format!(
            "WASMAN01\t1\tPlayerDemo\nav\t/{name}.bao\t{hash}\t{}\t/{name}.idx\n",
            raw.len()
        );
        fs::write(dir.join(format!("{name}.bao")), pack)?;
        fs::write(dir.join(format!("{name}.idx")), index)?;
        fs::write(dir.join(format!("{name}.wasm.wasman")), manifest)?;
        println!(
            "http://localhost:8080/{name}.wasm  {}–{} ms",
            start * 40,
            end * 40
        );
    }
    Ok(())
}
