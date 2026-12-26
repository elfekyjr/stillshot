use crate::{
    imaging::{message, Result},
    library, platform,
};
use rfd::{MessageButtons, MessageDialog, MessageDialogResult};
use std::{fs, os::windows::fs::MetadataExt, path::PathBuf, process::Command, time::Duration};

const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Stillshot";
const MARKER: &str = ".stillshot-install";
pub enum Mode {
    Install,
    Uninstall,
}

pub fn mode() -> Option<Mode> {
    if std::env::args_os().any(|arg| arg == "--uninstall") {
        return Some(Mode::Uninstall);
    }
    std::env::current_exe()
        .ok()?
        .file_stem()?
        .to_string_lossy()
        .contains("-Setup")
        .then_some(Mode::Install)
}
fn base(var: &str) -> Result<PathBuf> {
    let path =
        PathBuf::from(std::env::var_os(var).ok_or("A Windows system directory is unavailable.")?);
    if !path.is_absolute() {
        return Err("Invalid system directory.".into());
    }
    Ok(path)
}
fn destination(create: bool) -> Result<PathBuf> {
    let programs = base("LOCALAPPDATA")?.join("Programs");
    let install = programs.join("Stillshot");
    for dir in [&programs, &install] {
        if create {
            fs::create_dir_all(dir).map_err(message)?;
        }
        let meta = fs::symlink_metadata(dir).map_err(message)?;
        if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 {
            return Err("Redirected install directory.".into());
        }
    }
    Ok(install)
}
fn registry(args: &[&str]) -> Result<()> {
    if !Command::new(base("SystemRoot")?.join("System32/reg.exe"))
        .args(args)
        .output()
        .map_err(message)?
        .status
        .success()
    {
        return Err("Windows could not update the Installed Apps entry.".into());
    }
    Ok(())
}
fn notify(result: Result<&str>) {
    match result {
        Ok(text) => MessageDialog::new()
            .set_title("Stillshot")
            .set_description(text)
            .show(),
        Err(text) => MessageDialog::new()
            .set_title("Stillshot")
            .set_level(rfd::MessageLevel::Error)
            .set_description(text)
            .show(),
    };
}
pub fn run(mode: Mode) -> eframe::Result {
    let question = match mode {
        Mode::Install => "Install Stillshot for this account?",
        Mode::Uninstall => "Remove Stillshot and the local library? Exported files stay on disk.",
    };
    if MessageDialog::new()
        .set_title("Stillshot")
        .set_description(question)
        .set_buttons(MessageButtons::YesNo)
        .show()
        == MessageDialogResult::Yes
    {
        match mode {
            Mode::Install => notify(install()),
            Mode::Uninstall => {
                if let Err(error) = start_cleanup() {
                    notify(Err(error));
                }
            }
        }
    }
    Ok(())
}
fn install() -> Result<&'static str> {
    let dir = destination(true)?;
    let app = dir.join("Stillshot.exe");
    if app.exists() && fs::read(dir.join(MARKER)).ok().as_deref() != Some(b"Stillshot") {
        return Err("Uninstall the previous Stillshot build from Windows Settings first.".into());
    }
    let source = std::env::current_exe().map_err(message)?;
    let mut staged = tempfile::NamedTempFile::new_in(&dir).map_err(message)?;
    std::io::copy(
        &mut fs::File::open(source).map_err(message)?,
        staged.as_file_mut(),
    )
    .map_err(message)?;
    staged.persist(&app).map_err(message)?;
    fs::write(dir.join(MARKER), b"Stillshot").map_err(message)?;
    let uninstall = format!("\"{}\" --uninstall", app.display());
    for (key, value) in [
        ("DisplayName", "Stillshot"),
        ("DisplayVersion", env!("CARGO_PKG_VERSION")),
        ("UninstallString", &uninstall),
        ("DisplayIcon", &app.to_string_lossy()),
    ] {
        registry(&["ADD", KEY, "/v", key, "/t", "REG_SZ", "/d", value, "/f"])?;
    }
    Ok("Stillshot is installed in Local AppData → Programs → Stillshot.")
}
fn start_cleanup() -> Result<()> {
    let helper = tempfile::Builder::new()
        .prefix("Stillshot-Uninstall-")
        .suffix(".exe")
        .tempfile()
        .map_err(message)?;
    fs::copy(std::env::current_exe().map_err(message)?, helper.path()).map_err(message)?;
    let (file, path) = helper.keep().map_err(message)?;
    drop(file);
    Command::new(path)
        .arg("--finish-uninstall")
        .spawn()
        .map_err(message)?;
    Ok(())
}
pub fn cleanup() {
    notify((|| {
        let _guard = (0..30)
            .find_map(|_| {
                let lock = platform::single_instance().ok();
                if lock.is_none() {
                    std::thread::sleep(Duration::from_millis(100));
                }
                lock
            })
            .ok_or("Quit Stillshot before uninstalling.")?;
        let dir = destination(false)?;
        if fs::read(dir.join(MARKER)).map_err(message)? != b"Stillshot" {
            return Err("The installed copy could not be verified.".into());
        }
        library::remove_local_data()?;
        fs::remove_file(dir.join("Stillshot.exe")).map_err(message)?;
        fs::remove_file(dir.join(MARKER)).map_err(message)?;
        let _ = fs::remove_dir(dir);
        registry(&["DELETE", KEY, "/f"])?;
        Ok("Stillshot and its local library were removed.")
    })());
}
