use wasos_protocol::SurfaceError;

#[cfg(feature = "surface")]
fn boot_output(features: &str) -> String {
    let output = std::process::Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "run",
            "--quiet",
            "--offline",
            "--locked",
            "--no-default-features",
            "--features",
            features,
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn surface_feature() {
    #[cfg(not(feature = "surface"))]
    {
        let host = wasos_app::boot().unwrap();
        assert!(!host.provider_ids().contains(&7));
        assert_eq!(host.surface_stats(), Err(SurfaceError::Unavailable));
        let s = host.open_session().unwrap();
        assert_eq!(
            host.create_surface(s.id(), 16, 16),
            Err(SurfaceError::Unavailable)
        );
    }

    #[cfg(feature = "surface")]
    {
        use wasos_protocol::{ColorRgba, DrawCommand};

        for (features, expected) in [
            ("", "WasOS: 0 providers\n"),
            ("surface", "WasOS: 1 providers\nprovider 7\n"),
            (
                "alpha,surface",
                "WasOS: 2 providers\nprovider 1\nprovider 7\n",
            ),
            (
                "beta,surface",
                "WasOS: 2 providers\nprovider 2\nprovider 7\n",
            ),
            (
                "alpha,beta,surface",
                "WasOS: 3 providers\nprovider 1\nprovider 2\nprovider 7\n",
            ),
        ] {
            assert_eq!(boot_output(features), expected);
        }
        if cfg!(all(
            feature = "worker-process",
            feature = "shell",
            feature = "data-plane"
        )) {
            assert_eq!(
                boot_output("alpha,beta,worker-process,shell,data-plane,surface"),
                "WasOS: 6 providers\nprovider 1\nprovider 2\nprovider 4\nprovider 5\nprovider 6\nprovider 7\n"
            );
        }

        let empty = wasos_app::Host::default();
        assert_eq!(empty.surface_stats(), Err(SurfaceError::Unavailable));

        let host = wasos_app::boot().unwrap();
        assert!(host.provider_ids().contains(&7));
        assert!(host.install_surface().is_err());

        let s1 = host.open_session().unwrap();
        let surf = host.create_surface(s1.id(), 16, 8).unwrap();
        assert_eq!(
            host.surface_stats(),
            Ok(wasos_app::SurfaceStats {
                active_surfaces: 1,
                allocated_bytes: 0,
            })
        );
        assert_eq!(
            host.present_surface(
                s1.id(),
                surf,
                &[DrawCommand::Clear(ColorRgba::new(1, 2, 3, 255))],
            ),
            Ok(1)
        );
        assert_eq!(
            host.surface_stats(),
            Ok(wasos_app::SurfaceStats {
                active_surfaces: 1,
                allocated_bytes: 16 * 8 * 4,
            })
        );

        drop(s1);
        assert_eq!(
            host.surface_stats(),
            Ok(wasos_app::SurfaceStats {
                active_surfaces: 0,
                allocated_bytes: 0,
            })
        );

        #[cfg(feature = "shell")]
        {
            use wasos_protocol::{Rect, VerifiedOrigin};

            let tab = host
                .open_tab(VerifiedOrigin::local("tab-surface.wasm").unwrap())
                .unwrap();
            let sid = host.tab_session(tab).unwrap();
            let tab_surf = host
                .create_tab_surface(tab, Rect::new(0, 48, 16, 8).unwrap())
                .unwrap();
            assert_eq!(
                host.present_surface(
                    sid,
                    tab_surf,
                    &[DrawCommand::Clear(ColorRgba::new(4, 5, 6, 255))],
                ),
                Ok(1)
            );
            assert_eq!(
                host.surface_stats(),
                Ok(wasos_app::SurfaceStats {
                    active_surfaces: 1,
                    allocated_bytes: 16 * 8 * 4,
                })
            );
            assert_eq!(host.close_tab(tab), Ok(true));
            assert_eq!(
                host.surface_stats(),
                Ok(wasos_app::SurfaceStats {
                    active_surfaces: 0,
                    allocated_bytes: 0,
                })
            );
            assert_eq!(host.active_sessions(), 0);
        }
    }
}

#[cfg(all(feature = "surface", feature = "shell", feature = "worker-process"))]
mod isolated_surface {
    use std::{
        env,
        fs::{self, File},
        io::ErrorKind,
        process::Command,
        time::Duration,
    };
    use wasos_app::SurfaceStats;
    use wasos_kernel::Kernel;
    use wasos_protocol::{
        ColorRgba, DrawCommand, Provider, Rect, Scope, SurfaceError, SurfaceLimits, VerifiedOrigin,
    };
    use wasos_worker::read_module;

    fn supervised(name: &str, test: impl FnOnce()) {
        if env::var_os("WASOS_G05_CHILD").is_none() {
            let status = Command::new("timeout")
                .args(["--signal=KILL", "5s"])
                .arg(env::current_exe().unwrap())
                .args(["--exact", name])
                .env("WASOS_G05_CHILD", "1")
                .status()
                .unwrap();
            assert!(status.success(), "{status}");
            return;
        }

        struct Witness;
        impl Provider for Witness {
            fn id(&self) -> u64 {
                1
            }
        }
        let mut kernel = Kernel::default();
        kernel.register(Witness).unwrap();
        let mut port = kernel.open_session().unwrap();
        let scope = Scope {
            provider: 1,
            operation: 1,
            resource: 1,
        };
        let mut token = || {
            kernel
                .grant(&mut port, scope, Duration::from_secs(1))
                .unwrap()
                .0
        };
        let before = token();
        test();
        assert_eq!(token(), before + 1, "el host concedió permisos");
    }

    fn live_children() -> Vec<u32> {
        let mut children = Vec::new();
        for entry in fs::read_dir("/proc/self/task").unwrap() {
            let path = entry.unwrap().path().join("children");
            let text = match fs::read_to_string(path) {
                Ok(text) => text,
                Err(err) if err.kind() == ErrorKind::NotFound => continue,
                Err(err) => panic!("{err}"),
            };
            for pid in text.split_whitespace() {
                children.push(pid.parse().unwrap());
            }
        }
        children
    }

    fn fixture(name: &str) -> Vec<u8> {
        read_module(File::open(format!("tests/fixtures/{name}.wasm")).unwrap()).unwrap()
    }

    pub fn run_first_frame() {
        supervised("first_frame", || {
            assert!(live_children().is_empty());
            let host = wasos_app::boot().unwrap();
            let ids = host.provider_ids();
            assert!(ids.contains(&4) && ids.contains(&5) && ids.contains(&7));

            let (tab, job) = host
                .open_tab_job(VerifiedOrigin::local("answer.wasm").unwrap())
                .unwrap();
            let sid = host.tab_session(tab).unwrap();
            let surf = host
                .create_tab_surface(tab, Rect::new(0, 48, 32, 16).unwrap())
                .unwrap();

            assert_eq!(host.surface_initialized(sid, surf), Ok(false));
            assert_eq!(host.surface_frame_seq(sid, surf), Ok(0));
            assert_eq!(
                host.surface_stats(),
                Ok(SurfaceStats {
                    active_surfaces: 1,
                    allocated_bytes: 0,
                })
            );
            assert_eq!(host.surface_pixel(sid, surf, 0, 0), Ok(None));

            assert!(job.run(&fixture("answer")));
            let code = host.take_tab_result(tab).unwrap().unwrap().unwrap();
            assert_eq!(code, 42);

            let bg = ColorRgba::new(16, 24, 32, 255);
            let fg = ColorRgba::new(code as u8, (code * 3) as u8, 200, 255);
            let commands = [
                DrawCommand::Clear(bg),
                DrawCommand::FillRect {
                    rect: Rect::new(4, 2, 8, 6).unwrap(),
                    color: fg,
                },
            ];
            assert_eq!(host.present_surface(sid, surf, &commands), Ok(1));
            assert_eq!(host.surface_initialized(sid, surf), Ok(true));
            assert_eq!(
                host.surface_stats(),
                Ok(SurfaceStats {
                    active_surfaces: 1,
                    allocated_bytes: 32 * 16 * 4,
                })
            );
            assert_eq!(host.surface_pixel(sid, surf, 0, 0), Ok(Some(bg)));
            assert_eq!(host.surface_pixel(sid, surf, 4, 2), Ok(Some(fg)));
            assert_eq!(host.surface_pixel(sid, surf, 11, 7), Ok(Some(fg)));
            assert_eq!(host.surface_pixel(sid, surf, 12, 7), Ok(Some(bg)));

            assert_eq!(host.close_tab(tab), Ok(true));
            assert_eq!(host.active_sessions(), 0);
            assert_eq!(
                host.surface_stats(),
                Ok(SurfaceStats {
                    active_surfaces: 0,
                    allocated_bytes: 0,
                })
            );
            assert!(live_children().is_empty());
        });
    }

    pub fn run_oversized_surface() {
        let host = wasos_app::Host::default();
        host.install_shell().unwrap();
        host.install_surface_with_limits(
            SurfaceLimits::new(2, 64, 64, 32 * 32, 32 * 32 * 4, 2).unwrap(),
        )
        .unwrap();

        let t_good = host
            .open_tab(VerifiedOrigin::https("good.example", None).unwrap())
            .unwrap();
        let t_evil = host
            .open_tab(VerifiedOrigin::local("evil.wasm").unwrap())
            .unwrap();
        let s_good = host.tab_session(t_good).unwrap();
        let s_evil = host.tab_session(t_evil).unwrap();

        host.activate_tab(t_good).unwrap();
        let surf_good = host
            .create_tab_surface(t_good, Rect::new(0, 48, 32, 32).unwrap())
            .unwrap();
        let c_good = ColorRgba::new(20, 140, 220, 255);
        assert_eq!(
            host.present_surface(s_good, surf_good, &[DrawCommand::Clear(c_good)]),
            Ok(1)
        );

        host.activate_tab(t_evil).unwrap();
        assert_eq!(
            host.create_tab_surface(t_evil, Rect::new(0, 0, 16, 16).unwrap()),
            Err(SurfaceError::ChromeOverlap)
        );
        assert_eq!(
            host.create_tab_surface(t_evil, Rect::new(0, 47, 16, 16).unwrap()),
            Err(SurfaceError::ChromeOverlap)
        );

        assert_eq!(
            host.create_surface(s_evil, 65, 16),
            Err(SurfaceError::BudgetExceeded)
        );
        assert_eq!(
            host.create_surface(s_evil, 16, 65),
            Err(SurfaceError::BudgetExceeded)
        );
        assert_eq!(
            host.create_surface(s_evil, 64, 32),
            Err(SurfaceError::BudgetExceeded)
        );
        assert_eq!(
            host.create_surface(s_evil, u32::MAX, u32::MAX),
            Err(SurfaceError::BudgetExceeded)
        );
        assert_eq!(
            host.create_surface(s_evil, 0, 16),
            Err(SurfaceError::InvalidDimensions)
        );

        let surf_evil = host
            .create_tab_surface(t_evil, Rect::new(0, 48, 16, 16).unwrap())
            .unwrap();
        let c_evil = ColorRgba::new(255, 0, 0, 255);
        assert_eq!(
            host.present_surface(s_evil, surf_evil, &[DrawCommand::Clear(c_evil)]),
            Err(SurfaceError::BudgetExceeded)
        );
        assert_eq!(host.surface_initialized(s_evil, surf_evil), Ok(false));

        assert_eq!(
            host.present_surface(
                s_evil,
                surf_evil,
                &[
                    DrawCommand::Clear(c_evil),
                    DrawCommand::Clear(c_evil),
                    DrawCommand::Clear(c_evil),
                ]
            ),
            Err(SurfaceError::TooManyCommands)
        );
        assert_eq!(
            host.present_surface(
                s_evil,
                surf_evil,
                &[DrawCommand::FillRect {
                    rect: Rect::new(8, 0, 12, 4).unwrap(),
                    color: c_evil,
                }]
            ),
            Err(SurfaceError::InvalidCommand)
        );
        assert_eq!(
            host.present_surface(
                s_evil,
                surf_evil,
                &[DrawCommand::FillRect {
                    rect: Rect {
                        x: u32::MAX,
                        y: 0,
                        width: 1,
                        height: 1,
                    },
                    color: c_evil,
                }]
            ),
            Err(SurfaceError::InvalidCommand)
        );

        assert_eq!(
            host.present_surface(s_evil, surf_good, &[DrawCommand::Clear(c_evil)]),
            Err(SurfaceError::WrongOwner)
        );
        assert_eq!(
            host.resize_surface(s_evil, surf_good, 4, 4),
            Err(SurfaceError::WrongOwner)
        );
        assert_eq!(
            host.surface_pixel(s_evil, surf_good, 0, 0),
            Err(SurfaceError::WrongOwner)
        );
        assert_eq!(
            host.destroy_surface(s_evil, surf_good),
            Err(SurfaceError::WrongOwner)
        );

        assert_eq!(host.surface_frame_seq(s_good, surf_good), Ok(1));
        assert_eq!(
            host.surface_pixel(s_good, surf_good, 0, 0),
            Ok(Some(c_good))
        );
        let c_good2 = ColorRgba::new(30, 180, 90, 255);
        assert_eq!(
            host.present_surface(s_good, surf_good, &[DrawCommand::Clear(c_good2)]),
            Ok(2)
        );
        assert_eq!(
            host.surface_pixel(s_good, surf_good, 31, 31),
            Ok(Some(c_good2))
        );

        assert_eq!(host.close_tab(t_evil), Ok(true));
        assert_eq!(host.close_tab(t_good), Ok(true));
        assert_eq!(host.active_sessions(), 0);
        assert_eq!(
            host.surface_stats(),
            Ok(SurfaceStats {
                active_surfaces: 0,
                allocated_bytes: 0,
            })
        );
    }
}

#[cfg(all(feature = "surface", feature = "shell", feature = "worker-process"))]
#[test]
fn first_frame() {
    isolated_surface::run_first_frame();
}

#[cfg(all(feature = "surface", feature = "shell", feature = "worker-process"))]
#[test]
fn oversized_surface() {
    isolated_surface::run_oversized_surface();
}
