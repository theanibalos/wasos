use crate::Host;

pub(super) fn default_aot_cache_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|h| h.join(".cache"))
        })
        .map(|root| root.join("wasos").join("aot"))
}

fn default_aot_key_path() -> Option<std::path::PathBuf> {
    std::env::var_os("XDG_STATE_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|h| h.join(".local").join("state"))
        })
        .map(|root| root.join("wasos").join("aot.key"))
}

#[cfg(test)]
pub(super) fn enable_default_aot_cache_at(
    host: &Host,
    aot_dir: &std::path::Path,
    purge: bool,
    disable: bool,
) -> bool {
    enable_default_aot_cache_with_key_at(host, aot_dir, None, purge, disable)
}

pub(super) fn enable_default_aot_cache_with_key_at(
    host: &Host,
    aot_dir: &std::path::Path,
    key_path: Option<&std::path::Path>,
    purge: bool,
    disable: bool,
) -> bool {
    let open = |host: &Host| match key_path {
        Some(key) => {
            host.enable_aot_cache_with_key(aot_dir, key, wasos_protocol::AotCacheLimits::default())
        }
        None => host.enable_aot_cache(aot_dir, wasos_protocol::AotCacheLimits::default()),
    };
    if purge {
        if aot_dir.exists() && open(host).is_ok() {
            let _ = host.clear_aot_cache();
        }
        if disable {
            let _ = host.disable_aot_cache();
            return false;
        }
    }
    if disable {
        return false;
    }
    open(host).is_ok()
}

pub(super) fn enable_default_aot_cache(host: &Host) {
    let purge = std::env::var_os("WASOS_PURGE_AOT_CACHE").is_some_and(|v| v == "1");
    let disable = std::env::var_os("WASOS_NO_AOT_CACHE").is_some_and(|v| v == "1");
    if let Some(aot_dir) = default_aot_cache_dir() {
        let key_path = default_aot_key_path();
        let _ = enable_default_aot_cache_with_key_at(
            host,
            &aot_dir,
            key_path.as_deref(),
            purge,
            disable,
        );
    }
}
