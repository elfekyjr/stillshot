#[cfg(windows)]
#[path = "windows_setup.rs"]
mod windows;
#[cfg(windows)]
pub use windows::{cleanup, mode, run};

#[cfg(target_os = "macos")]
pub use mac::{mode, run};

#[cfg(target_os = "macos")]
mod mac {
    use crate::{
        imaging::{message, Result},
        library, ui,
    };
    use eframe::egui;
    use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
    use std::{
        fs,
        path::{Path, PathBuf},
        process::Command,
    };

    const APP: &str = "org.stillshot.ScreenshotEditor";
    const UNINSTALLER: &str = "org.stillshot.Uninstaller";
    const BUNDLES: [(&str, &str); 2] = [
        ("Stillshot.app", APP),
        ("Uninstall Stillshot.app", UNINSTALLER),
    ];
    #[derive(Clone, Copy)]
    pub enum Mode {
        Install,
        Uninstall,
    }

    pub fn mode() -> Option<Mode> {
        let binary = std::env::current_exe().ok()?;
        let app = binary.ancestors().nth(3)?.file_name()?;
        match app.to_str()? {
            "Install Stillshot.app" => Some(Mode::Install),
            "Uninstall Stillshot.app" => Some(Mode::Uninstall),
            _ => None,
        }
    }

    pub fn run(mode: Mode) -> eframe::Result {
        let title = match mode {
            Mode::Install => "Install Stillshot",
            Mode::Uninstall => "Uninstall Stillshot",
        };
        let options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([480.0, 275.0])
                .with_resizable(false),
            ..Default::default()
        };
        eframe::run_native(
            title,
            options,
            Box::new(move |cc| {
                ui::style(&cc.egui_ctx);
                Ok(Box::new(Utility { mode, result: None }))
            }),
        )
    }

    struct Utility {
        mode: Mode,
        result: Option<Result<String>>,
    }
    impl eframe::App for Utility {
        fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
            egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(24)).show(ctx, |ui| {
                let (title, description, button) = match self.mode {
                    Mode::Install => ("Install Stillshot", "Install Stillshot and its uninstaller in Applications. Your existing screenshot library stays in place.", "Install"),
                    Mode::Uninstall => ("Uninstall Stillshot", "Permanently delete the installed apps, local screenshot library, and settings for this account. Images exported elsewhere stay on disk.", "Delete Stillshot and library"),
                };
                ui.heading(title);
                ui.add_space(8.0);
                ui.label(description);
                ui.add_space(12.0);
                if let Some(result) = &self.result {
                    let text = match result { Ok(text) => text, Err(text) => text };
                    ui.label(text);
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.button(if self.result.is_some() { "Close" } else { "Cancel" }).clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    if self.result.as_ref().is_none_or(|result| result.is_err()) && ui.button(button).clicked() {
                        self.result = Some(if running() { Err("Quit Stillshot before continuing.".into()) } else {
                            match self.mode { Mode::Install => install(), Mode::Uninstall => uninstall() }
                        });
                    }
                });
            });
        }
    }

    fn running() -> bool {
        unsafe {
            let id: Retained<AnyObject> = msg_send![class!(NSString), stringWithUTF8String: c"org.stillshot.ScreenshotEditor".as_ptr()];
            let instances: Retained<AnyObject> = msg_send![class!(NSRunningApplication), runningApplicationsWithBundleIdentifier: &*id];
            let count: usize = msg_send![&*instances, count];
            count > 0
        }
    }

    fn exists(path: &Path) -> bool {
        fs::symlink_metadata(path).is_ok()
    }
    fn validate(path: &Path, expected: &str) -> Result<()> {
        let metadata = fs::symlink_metadata(path).map_err(message)?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err("Expected an app bundle, not a redirect.".into());
        }
        let plist = path.join("Contents/Info.plist");
        let output = Command::new("/usr/libexec/PlistBuddy")
            .args(["-c", "Print CFBundleIdentifier"])
            .arg(plist)
            .output()
            .map_err(message)?;
        if !output.status.success() || String::from_utf8_lossy(&output.stdout).trim() != expected {
            return Err(format!(
                "Refusing to change unrecognized app at {}.",
                path.display()
            ));
        }
        Ok(())
    }

    fn install() -> Result<String> {
        let binary = std::env::current_exe().map_err(message)?;
        let source = binary
            .ancestors()
            .nth(4)
            .ok_or("Open the installer from the Stillshot disk image.")?;
        let selected;
        let source = if source.join("Stillshot.app").is_dir() {
            source
        } else {
            selected = rfd::FileDialog::new()
                .set_title("Choose the mounted Stillshot disk image")
                .set_directory("/Volumes")
                .pick_folder()
                .ok_or("Installation cancelled. Open the DMG and select its mounted volume.")?;
            &selected
        };
        let system = Path::new("/Applications");
        let mut staging = tempfile::Builder::new();
        staging.prefix(".Stillshot-");
        let home_apps;
        let (target, stage) = match staging.tempdir_in(system) {
            Ok(stage) => (system, stage),
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                if BUNDLES.iter().any(|(name, _)| exists(&system.join(name))) {
                    return Err("Finder needs administrator approval to replace the existing apps in /Applications. Drag both apps from the DMG into Applications.".into());
                }
                home_apps =
                    PathBuf::from(std::env::var_os("HOME").ok_or("Home folder is unavailable.")?)
                        .join("Applications");
                fs::create_dir_all(&home_apps).map_err(message)?;
                let stage = staging.tempdir_in(&home_apps).map_err(message)?;
                (home_apps.as_path(), stage)
            }
            Err(error) => return Err(message(error)),
        };
        install_bundles(source, target, stage)
    }

    fn install_bundles(source: &Path, target: &Path, stage: tempfile::TempDir) -> Result<String> {
        for (name, id) in BUNDLES {
            let input = source.join(name);
            validate(&input, id)?;
            if !Command::new("/usr/bin/codesign")
                .args(["--verify", "--strict"])
                .arg(&input)
                .status()
                .map_err(message)?
                .success()
            {
                return Err(format!("The signature check failed for {name}."));
            }
            let output = target.join(name);
            if exists(&output) {
                validate(&output, id)?;
            }
        }
        for (name, _) in BUNDLES {
            if !Command::new("/usr/bin/ditto")
                .arg(source.join(name))
                .arg(stage.path().join(name))
                .status()
                .map_err(message)?
                .success()
            {
                return Err(format!("Could not stage {name}."));
            }
        }
        let mut moved = Vec::new();
        let mut backups = Vec::new();
        let result = (|| -> std::io::Result<()> {
            for (name, _) in BUNDLES {
                let path = target.join(name);
                if exists(&path) {
                    let backup = stage.path().join(format!("Previous {name}"));
                    fs::rename(&path, &backup)?;
                    backups.push((path.clone(), backup));
                }
                fs::rename(stage.path().join(name), &path)?;
                moved.push(path);
            }
            Ok(())
        })();
        if let Err(error) = result {
            let mut restored = true;
            for path in moved {
                restored &= fs::remove_dir_all(path).is_ok();
            }
            for (path, backup) in backups {
                restored &= fs::rename(backup, path).is_ok();
            }
            if !restored {
                let recovery = stage.keep();
                return Err(format!(
                    "Installation rollback needs attention. Backups: {}",
                    recovery.display()
                ));
            }
            return Err(message(error));
        }
        Ok(format!(
            "Installed Stillshot and Uninstall Stillshot in {}.",
            target.display()
        ))
    }

    #[test]
    #[ignore = "requires a mounted signed Stillshot DMG"]
    fn installs_and_upgrades_signed_bundles() {
        let source = PathBuf::from(std::env::var_os("STILLSHOT_TEST_DMG").unwrap());
        let target = tempfile::tempdir().unwrap();
        for _ in 0..2 {
            let stage = tempfile::tempdir_in(target.path()).unwrap();
            install_bundles(&source, target.path(), stage).unwrap();
            for (name, id) in BUNDLES {
                validate(&target.path().join(name), id).unwrap();
            }
        }
        assert_eq!(fs::read_dir(target.path()).unwrap().count(), 2);
    }

    fn uninstall() -> Result<String> {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or("Home folder is unavailable.")?;
        let user_library = home.join("Library");
        let permission = Command::new("/usr/bin/tccutil")
            .args(["reset", "ScreenCapture", APP])
            .output()
            .is_ok_and(|result| result.status.success());
        let mut failures = Vec::new();
        if let Err(error) = library::remove_local_data() {
            failures.push(error);
        }
        for location in [home.join("Applications"), PathBuf::from("/Applications")] {
            for (name, id) in BUNDLES {
                let app = location.join(name);
                if exists(&app) {
                    if let Err(error) =
                        validate(&app, id).and_then(|_| fs::remove_dir_all(&app).map_err(message))
                    {
                        failures.push(format!("{}: {error}", app.display()));
                    }
                }
            }
        }
        for name in [
            "Caches/org.stillshot.ScreenshotEditor",
            "Logs/Stillshot",
            "Preferences/org.stillshot.ScreenshotEditor.plist",
            "Saved Application State/org.stillshot.ScreenshotEditor.savedState",
        ] {
            let path = user_library.join(name);
            if let Ok(metadata) = fs::symlink_metadata(&path) {
                let result = if metadata.is_dir() && !metadata.file_type().is_symlink() {
                    fs::remove_dir_all(&path)
                } else {
                    fs::remove_file(&path)
                };
                if let Err(error) = result {
                    failures.push(format!("{}: {error}", path.display()));
                }
            }
        }
        if !failures.is_empty() {
            return Err(format!(
                "Some items could not be removed: {}",
                failures.join("; ")
            ));
        }
        Ok(if permission { "Stillshot and the local library were removed." }
            else { "Stillshot and the local library were removed. Remove any remaining Screen Recording entry in System Settings." }.into())
    }
}
