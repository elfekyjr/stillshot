use crate::imaging::{self, Result};
use image::{ImageFormat, RgbaImage};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{mpsc, Arc},
    thread::JoinHandle,
    time::{SystemTime, UNIX_EPOCH},
};

fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn safe_dir(path: &Path, create: bool) -> Result<()> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && create => {
            match fs::create_dir(path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(imaging::message(error)),
            }
            fs::symlink_metadata(path).map_err(imaging::message)?
        }
        Err(error) => return Err(imaging::message(error)),
    };
    if is_link(&metadata) || !metadata.is_dir() {
        return Err("Stillshot refuses to use a redirected or non-directory library path.".into());
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if metadata.mode() & 0o777 != 0o700 {
            fs::set_permissions(path, fs::Permissions::from_mode(0o700))
                .map_err(imaging::message)?;
        }
    }
    Ok(())
}

pub fn base() -> Result<PathBuf> {
    #[cfg(windows)]
    let local = PathBuf::from(
        std::env::var_os("LOCALAPPDATA").ok_or("Windows Local App Data is unavailable.")?,
    );
    #[cfg(target_os = "macos")]
    let local = PathBuf::from(std::env::var_os("HOME").ok_or("The home folder is unavailable.")?)
        .join("Library/Application Support");
    if !local.is_absolute() {
        return Err("The application data folder must be an absolute path.".into());
    }
    Ok(local.join("Stillshot"))
}

pub fn remove_local_data() -> Result<()> {
    let root = base()?;
    match fs::symlink_metadata(&root) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(metadata) if metadata.is_dir() && !is_link(&metadata) => {
            fs::remove_dir_all(root).map_err(imaging::message)
        }
        Ok(_) => Err("Stillshot refuses to remove a redirected data directory.".into()),
        Err(error) => Err(imaging::message(error)),
    }
}

pub struct Library {
    root: PathBuf,
    counter: u64,
}
impl Library {
    pub fn new(root: PathBuf) -> Result<Self> {
        safe_dir(&root, true)?;
        safe_dir(&root.join("Library"), true)?;
        Ok(Self { root, counter: 0 })
    }
    fn folder(&self) -> Result<PathBuf> {
        safe_dir(&self.root, false)?;
        let folder = self.root.join("Library");
        safe_dir(&folder, false)?;
        Ok(folder)
    }
    pub fn entries(&self) -> Result<Vec<PathBuf>> {
        let folder = self.folder()?;
        let mut entries = Vec::new();
        for entry in fs::read_dir(folder).map_err(imaging::message)?.flatten() {
            let path = entry.path();
            if path.extension().and_then(|value| value.to_str()) == Some("png")
                && fs::symlink_metadata(&path)
                    .is_ok_and(|metadata| metadata.is_file() && !is_link(&metadata))
            {
                entries.push(path);
            }
        }
        entries.sort_unstable_by(|a, b| b.cmp(a));
        Ok(entries)
    }
    pub fn new_path(&mut self) -> Result<PathBuf> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(imaging::message)?
            .as_millis();
        self.counter = self
            .counter
            .checked_add(1)
            .ok_or("Library identifier overflow.")?;
        Ok(self.folder()?.join(format!(
            "{now:016}-{}-{:06}.png",
            std::process::id(),
            self.counter
        )))
    }
}

pub struct Save {
    pub image: Arc<RgbaImage>,
    pub path: PathBuf,
    pub replace: bool,
}

pub struct Writer {
    sender: Option<mpsc::SyncSender<Save>>,
    thread: Option<JoinHandle<()>>,
}

impl Writer {
    pub fn new(report: impl Fn(PathBuf, Result<()>) + Send + 'static) -> Self {
        let (sender, receiver) = mpsc::sync_channel::<Save>(1);
        let thread = std::thread::spawn(move || {
            while let Ok(job) = receiver.recv() {
                let result = (|| {
                    let folder = job.path.parent().ok_or("Missing library folder.")?;
                    safe_dir(folder.parent().ok_or("Missing library root.")?, false)?;
                    safe_dir(folder, false)?;
                    if let Ok(metadata) = fs::symlink_metadata(&job.path) {
                        if is_link(&metadata) || !metadata.is_file() {
                            return Err("Unexpected file at the screenshot location.".into());
                        }
                    }
                    imaging::save(&job.image, &job.path, ImageFormat::Png, job.replace)
                })();
                report(job.path, result);
            }
        });
        Self {
            sender: Some(sender),
            thread: Some(thread),
        }
    }
    pub fn submit(&self, job: Save, wait: bool) -> bool {
        let Some(sender) = self.sender.as_ref() else {
            return false;
        };
        if wait {
            sender.send(job).is_ok()
        } else {
            sender.try_send(job).is_ok()
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_and_lists_a_local_image() {
        let temp = tempfile::tempdir().unwrap();
        let mut library = Library::new(temp.path().join("Stillshot")).unwrap();
        let path = library.new_path().unwrap();
        let (send, receive) = mpsc::channel();
        let writer = Writer::new(move |path, result| {
            let _ = send.send((path, result));
        });
        assert!(writer.submit(
            Save {
                image: Arc::new(RgbaImage::new(12, 8)),
                path: path.clone(),
                replace: false
            },
            true
        ));
        assert_eq!(receive.recv().unwrap(), (path.clone(), Ok(())));
        assert_eq!(library.entries().unwrap(), vec![path]);
    }

    #[cfg(unix)]
    #[test]
    fn rejects_a_redirected_library() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("Stillshot");
        let target = temp.path().join("Outside");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&target).unwrap();
        std::os::unix::fs::symlink(target, root.join("Library")).unwrap();
        assert!(Library::new(root).is_err());
    }
}
