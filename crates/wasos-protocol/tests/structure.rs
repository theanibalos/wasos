use std::any::TypeId;
use std::fs;
use std::net::{IpAddr, Ipv4Addr};
use std::path::Path;

const EXPECTED_MODULES: &[&str] = &[
    "kernel", "worker", "shell", "data", "surface", "input", "fs", "net", "https", "nav", "cache",
    "blocks", "abi", "audio", "display", "gpu", "manifest", "media", "storage", "ws",
];

#[test]
fn protocol_domain_modules_reexport_api() {
    assert_eq!(
        TypeId::of::<wasos_protocol::manifest::ResourceManifest>(),
        TypeId::of::<wasos_protocol::ResourceManifest>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::media::MediaLimits>(),
        TypeId::of::<wasos_protocol::MediaLimits>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::kernel::Frame<'static>>(),
        TypeId::of::<wasos_protocol::Frame<'static>>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::worker::WorkerReply>(),
        TypeId::of::<wasos_protocol::WorkerReply>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::shell::VerifiedOrigin>(),
        TypeId::of::<wasos_protocol::VerifiedOrigin>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::data::DataPlaneLimits>(),
        TypeId::of::<wasos_protocol::DataPlaneLimits>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::surface::SurfaceLimits>(),
        TypeId::of::<wasos_protocol::SurfaceLimits>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::input::InputEvent>(),
        TypeId::of::<wasos_protocol::InputEvent>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::fs::FileLimits>(),
        TypeId::of::<wasos_protocol::FileLimits>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::net::NetUrl>(),
        TypeId::of::<wasos_protocol::NetUrl>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::net::FetchLimits>(),
        TypeId::of::<wasos_protocol::FetchLimits>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::net::FetchRequest>(),
        TypeId::of::<wasos_protocol::FetchRequest>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::net::FetchResponseMeta>(),
        TypeId::of::<wasos_protocol::FetchResponseMeta>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::net::FetchOriginPolicy>(),
        TypeId::of::<wasos_protocol::FetchOriginPolicy>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::ws::WsLimits>(),
        TypeId::of::<wasos_protocol::WsLimits>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::ws::WsUrl>(),
        TypeId::of::<wasos_protocol::WsUrl>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::ws::WsOriginPolicy>(),
        TypeId::of::<wasos_protocol::WsOriginPolicy>()
    );
    let ip = IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34));
    assert_eq!(
        wasos_protocol::net::is_public_ip(ip),
        wasos_protocol::is_public_ip(ip)
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::https::HttpsLimits>(),
        TypeId::of::<wasos_protocol::HttpsLimits>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::nav::AppRoute>(),
        TypeId::of::<wasos_protocol::AppRoute>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::cache::ContentHash>(),
        TypeId::of::<wasos_protocol::ContentHash>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::blocks::BlockLimits>(),
        TypeId::of::<wasos_protocol::BlockLimits>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::abi::AbiLimits>(),
        TypeId::of::<wasos_protocol::AbiLimits>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::abi::AbiResourceInfo>(),
        TypeId::of::<wasos_protocol::AbiResourceInfo>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::display::DisplayConfig>(),
        TypeId::of::<wasos_protocol::DisplayConfig>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::gpu::GpuLimits>(),
        TypeId::of::<wasos_protocol::GpuLimits>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::gpu::NativeWindowHandle>(),
        TypeId::of::<wasos_protocol::NativeWindowHandle>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::audio::AudioLimits>(),
        TypeId::of::<wasos_protocol::AudioLimits>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::audio::AudioFormat>(),
        TypeId::of::<wasos_protocol::AudioFormat>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::audio::AudioStats>(),
        TypeId::of::<wasos_protocol::AudioStats>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::storage::StorageLimits>(),
        TypeId::of::<wasos_protocol::StorageLimits>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::storage::StorageKey>(),
        TypeId::of::<wasos_protocol::StorageKey>()
    );
    assert_eq!(
        TypeId::of::<wasos_protocol::storage::StorageStats>(),
        TypeId::of::<wasos_protocol::StorageStats>()
    );

    let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for module in EXPECTED_MODULES {
        let path = src_dir.join(format!("{module}.rs"));
        assert!(path.is_file(), "falta módulo {}", path.display());
    }
    let lib_rs = fs::read_to_string(src_dir.join("lib.rs")).expect("leer src/lib.rs");
    assert!(
        lib_rs.lines().count() < 100,
        "src/lib.rs debería tener menos de 100 líneas, tiene {}",
        lib_rs.lines().count()
    );
}

#[test]
fn protocol_zero_dependencies_and_no_service_coupling() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let cargo_toml = fs::read_to_string(manifest_dir.join("Cargo.toml")).expect("leer Cargo.toml");
    for forbidden in [
        "[dependencies]",
        "[dev-dependencies]",
        "[build-dependencies]",
        "dependencies.",
    ] {
        assert!(
            !cargo_toml.contains(forbidden),
            "wasos-protocol/Cargo.toml no debe contener {forbidden}"
        );
    }

    let forbidden_tokens = [
        "unsafe",
        "wasos_kernel",
        "wasos_worker",
        "wasos_shell",
        "wasos_data",
        "wasos_surface",
        "wasos_input",
        "wasos_fs",
        "wasos_net",
        "wasos_https",
        "wasos_nav",
        "wasos_cache",
        "wasos_blocks",
        "wasos_display",
        "wasos_gpu",
        "wasos_audio",
        "wasos_storage",
        "wasos_app",
    ];

    let src_dir = manifest_dir.join("src");
    let mut rs_files = 0usize;
    for entry in fs::read_dir(&src_dir).expect("leer directorio src/") {
        let path = entry.expect("entrada de directorio").path();
        if path.extension().and_then(|s| s.to_str()) == Some("rs") {
            rs_files += 1;
            let content = fs::read_to_string(&path).expect("leer archivo fuente");
            for token in forbidden_tokens {
                assert!(
                    !content.contains(token),
                    "{} no debe contener {token}",
                    path.display()
                );
            }
        }
    }
    assert!(
        rs_files >= 17,
        "se esperaban al menos 17 archivos .rs en src/, encontrados {rs_files}"
    );
}
