//! Migration from the old per-user executable installer.
use crate::imaging::{message, Result};
use rfd::{MessageButtons, MessageDialog, MessageDialogResult};
use std::{fs, os::windows::fs::MetadataExt, path::PathBuf, process::Command};

const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Stillshot";
const MARKER: &str = ".stillshot-install";

fn legacy_dir() -> Result<PathBuf> {
    let local =
        PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("Local AppData is unavailable.")?);
    if !local.is_absolute() {
        return Err("Invalid Local AppData directory.".into());
    }
    let programs = local.join("Programs");
    let install = programs.join("Stillshot");
    for path in [&programs, &install] {
        let metadata = fs::symlink_metadata(path).map_err(message)?;
        if !metadata.is_dir() || metadata.file_attributes() & 0x400 != 0 {
            return Err("The legacy install directory is redirected.".into());
        }
    }
    if fs::read(install.join(MARKER)).map_err(message)? != b"Stillshot" {
        return Err("The legacy Stillshot installation could not be verified.".into());
    }
    Ok(install)
}

pub fn available() -> bool {
    legacy_dir().is_ok_and(|dir| {
        std::env::current_exe().is_ok_and(|exe| exe.parent() != Some(dir.as_path()))
    })
}

pub fn remove() -> Result<String> {
    if MessageDialog::new().set_title("Remove old Stillshot installation?")
        .set_description("Remove the old Local AppData copy and its Installed Apps entry. Your screenshots will remain in the library.")
        .set_buttons(MessageButtons::YesNo).show() != MessageDialogResult::Yes {
        return Ok("Legacy removal cancelled.".into());
    }
    let dir = legacy_dir()?;
    if std::env::current_exe().map_err(message)?.parent() == Some(dir.as_path()) {
        return Err("Open the new Program Files copy before removing the old version.".into());
    }
    let app = dir.join("Stillshot.exe");
    match fs::remove_file(&app) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("Quit the old Stillshot app and retry. {error}")),
    }
    let windows = PathBuf::from(
        std::env::var_os("SystemRoot").ok_or("Windows system directory is unavailable.")?,
    );
    let reg = windows.join("System32/reg.exe");
    let entry = Command::new(&reg)
        .args(["QUERY", KEY, "/v", "UninstallString"])
        .output()
        .map_err(message)?;
    if entry.status.success()
        && String::from_utf8_lossy(&entry.stdout).contains(&*app.to_string_lossy())
    {
        if !Command::new(reg)
            .args(["DELETE", KEY, "/f"])
            .output()
            .map_err(message)?
            .status
            .success()
        {
            return Err("The old program was removed. Windows could not remove its Installed Apps entry. Retry the cleanup.".into());
        }
    }
    fs::remove_file(dir.join(MARKER)).map_err(message)?;
    let _ = fs::remove_dir(dir);
    Ok("The old Stillshot installation was removed.".into())
}
