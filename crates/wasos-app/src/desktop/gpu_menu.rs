//! Enumeración bajo demanda en otro proceso. El escritorio no carga Vulkan.
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Clone)]
pub(super) struct Choice {
    pub selector: String,
    pub label: String,
}

struct Probe {
    child: Child,
    started: Instant,
    output: std::sync::mpsc::Receiver<String>,
}

impl Drop for Probe {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

const PROBE_ALLOWED_ENV_VARS: &[&str] = &[
    "VK_ICD_FILENAMES",
    "VK_DRIVER_FILES",
    "MESA_VK_DEVICE_SELECT",
    "LIBGL_ALWAYS_SOFTWARE",
    "LP_NUM_THREADS",
];

fn probe_command(exe: &std::path::Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.arg("--list-gpus")
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for key in PROBE_ALLOWED_ENV_VARS {
        if let Some(val) = std::env::var_os(key) {
            cmd.env(key, val);
        }
    }
    cmd
}

impl Probe {
    fn start() -> Option<Self> {
        let exe = crate::wiring::gpu_child_binary().or_else(|| std::env::current_exe().ok())?;
        let mut child = probe_command(&exe).spawn().ok()?;
        let stdout = child.stdout.take()?;
        let (tx, output) = std::sync::mpsc::channel();
        let probe = Self {
            child,
            started: Instant::now(),
            output,
        };
        std::thread::Builder::new()
            .spawn(move || {
                let mut text = String::new();
                if stdout.take(65537).read_to_string(&mut text).is_ok() && text.len() <= 65536 {
                    let _ = tx.send(text);
                }
            })
            .ok()?;
        Some(probe)
    }
}

pub(super) struct Menu {
    probe: Option<Probe>,
    choices: Vec<Choice>,
    current: String,
    offset: usize,
}

impl Menu {
    pub fn open(explicit: Option<&str>) -> Self {
        let raw = explicit
            .map(str::to_owned)
            .or_else(|| std::env::var("WASOS_GPU_ADAPTER").ok());
        let current = raw
            .and_then(|s| crate::validate_gpu_adapter(&s).ok().flatten())
            .unwrap_or_else(|| "auto".into());
        let choices = [
            ("auto", "Automática"),
            ("performance", "Rendimiento · Preferir dedicada"),
            ("eco", "Ahorro · Preferir integrada"),
        ]
        .into_iter()
        .map(|(selector, label)| Choice {
            selector: selector.into(),
            label: label.into(),
        })
        .collect();
        Self {
            probe: Probe::start(),
            choices,
            current,
            offset: 0,
        }
    }

    pub fn poll(&mut self) -> bool {
        let Some(p) = self.probe.as_mut() else {
            return false;
        };
        if p.started.elapsed() < Duration::from_secs(3) {
            match p.child.try_wait() {
                Ok(None) => return false,
                Ok(Some(status)) if status.success() => match p.output.try_recv() {
                    Ok(text) => self.choices.extend(devices(&text)),
                    Err(std::sync::mpsc::TryRecvError::Empty) => return false,
                    Err(_) => {}
                },
                _ => {}
            }
        }
        self.probe = None;
        true
    }

    pub fn loading(&self) -> bool {
        self.probe.is_some()
    }

    pub fn rows(&self) -> Vec<String> {
        let mut rows: Vec<_> = self
            .choices
            .iter()
            .skip(self.offset)
            .take(5)
            .map(|c| {
                if self.current == c.selector {
                    format!("Actual · {}", c.label)
                } else {
                    c.label.clone()
                }
            })
            .collect();
        if self.loading() {
            rows.push("Buscando tarjetas…".into());
        } else if self.choices.len() == 3 {
            rows.push("Sin tarjetas disponibles".into());
        } else if self.choices.len() > 5 {
            rows.push(
                if self.offset + 5 < self.choices.len() {
                    "Más opciones ›"
                } else {
                    "Volver al inicio"
                }
                .into(),
            );
        }
        rows
    }

    pub fn select(&mut self, row: usize) -> Option<Choice> {
        if row >= 6 {
            return None;
        }
        let index = self.offset + row;
        if row < 5
            && let Some(choice) = self.choices.get(index)
        {
            return (choice.selector != self.current).then(|| choice.clone());
        }
        if self.choices.len() > 5 && row == (self.choices.len() - self.offset).min(5) {
            self.offset = if self.offset + 5 < self.choices.len() {
                self.offset + 5
            } else {
                0
            };
        }
        None
    }
}

fn devices(text: &str) -> Vec<Choice> {
    let mut result = Vec::new();
    for line in text.lines().take(64) {
        let Some((index, rest)) = line
            .strip_prefix("gpu index=")
            .and_then(|s| s.split_once(" id="))
        else {
            continue;
        };
        let Some((id, rest)) = rest.split_once(" type=") else {
            continue;
        };
        let Some((kind, rest)) = rest.split_once(" backend=Vulkan name=\"") else {
            continue;
        };
        let Some((name, _)) = rest.split_once("\" driver=\"") else {
            continue;
        };
        let Ok(n) = index.parse::<usize>() else {
            continue;
        };
        if n >= 64
            || n != result.len()
            || !id.contains(':')
            || !id.bytes().all(|b| b.is_ascii_hexdigit() || b == b':')
            || crate::validate_gpu_adapter(id).is_err()
        {
            continue;
        }
        let kind = match kind {
            "DiscreteGpu" => "Dedicada",
            "IntegratedGpu" => "Integrada",
            "Cpu" => "Software",
            _ => "Otra",
        };
        let name: String = name
            .chars()
            .filter(|c| c.is_ascii_graphic() || *c == ' ')
            .take(80)
            .collect();
        result.push(Choice {
            selector: id.to_owned(),
            label: format!("#{n} · {kind} · {name}"),
        });
    }
    let ids: Vec<_> = result.iter().map(|c| c.selector.clone()).collect();
    for (n, item) in result.iter_mut().enumerate() {
        if ids.iter().filter(|id| **id == item.selector).count() > 1 {
            item.selector = format!("index:{n}");
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gpu_menu_selection() {
        let line = r#"gpu index=0 id=10de:1f99 type=DiscreteGpu backend=Vulkan name="GTX 1650" driver="NVIDIA""#;
        let cards = devices(line);
        assert_eq!(cards[0].selector, "10de:1f99");
        assert!(cards[0].label.contains("GTX 1650"));
        let cards = devices(&format!("{line}\n{}", line.replace("index=0", "index=1")));
        assert_eq!(cards[1].selector, "index:1");
        let mut menu = Menu {
            probe: None,
            choices: cards.into_iter().cycle().take(6).collect(),
            current: "index:0".into(),
            offset: 0,
        };
        assert!(menu.rows()[0].starts_with("Actual · "));
        assert!(menu.select(0).is_none());
        let choice = menu.select(1).unwrap();
        assert_eq!(choice.selector, "index:1");
        let modal = super::super::build_confirm_modal_spec(
            &super::super::PendingHostConfirm::ChangeGpu(choice),
            "",
        );
        assert!(modal.body.contains("todas las pestañas"));
        assert_eq!(modal.deny_label, "Cancelar");
        assert!(menu.select(5).is_none());
        assert_eq!(menu.offset, 5);
        assert!(menu.select(1).is_none());
        assert_eq!(menu.offset, 0);
    }
    #[test]
    fn gpu_menu_invalid_attack() {
        assert!(
            devices(r#"gpu index=0 id=name:evil type=Cpu backend=Vulkan name="x" driver="y""#)
                .is_empty()
        );
        let mut menu = Menu {
            probe: None,
            choices: vec![],
            current: "auto".into(),
            offset: 0,
        };
        assert!(menu.select(usize::MAX).is_none());
        assert!(menu.select(0).is_none());
    }
    #[test]
    fn gpu_menu_probe_env_scrubbed() {
        let cmd = probe_command(std::path::Path::new("/usr/bin/wasos-app"));
        let args: Vec<_> = cmd.get_args().collect();
        assert_eq!(args, [std::ffi::OsStr::new("--list-gpus")]);
        for (key, value) in cmd.get_envs() {
            assert!(
                value.is_none()
                    || key
                        .to_str()
                        .is_some_and(|k| PROBE_ALLOWED_ENV_VARS.contains(&k)),
                "variable de entorno no permitida propagada: {key:?}"
            );
        }
    }
}
