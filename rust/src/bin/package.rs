//! Host-side release packager. Uses platform tools for formats Rust does not provide.
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn run(command: &mut Command) -> Result<()> {
    let status = command.status()?;
    if !status.success() {
        return Err(io::Error::other(format!("{command:?} failed: {status}")).into());
    }
    Ok(())
}

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let mode = args
        .next()
        .ok_or("Use mac-app, mac-dmg, or windows with an output path")?;
    let output = std::path::absolute(args.next().ok_or("Specify an output path")?)?;
    if args.next().is_some() || output.exists() {
        return Err("Specify one new output path".into());
    }
    fs::create_dir_all(output.parent().ok_or("Invalid output folder")?)?;
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = manifest.parent().ok_or("Repository root unavailable")?;
    if mode == "windows" {
        let target = env::var("STILLSHOT_WINDOWS_TARGET")
            .unwrap_or_else(|_| "x86_64-pc-windows-msvc".into());
        let dir = tempfile::tempdir()?;
        let target_dir = env::var_os("STILLSHOT_BUILD_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| dir.path().to_owned());
        build(&manifest, &target_dir, &target)?;
        if output.extension().and_then(|extension| extension.to_str()) != Some("msi") {
            return Err("Windows package output must have an .msi extension".into());
        }
        windows_msi(
            &target_dir.join(target).join("release/stillshot.exe"),
            &output,
        )?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    if mode == "mac-app" || mode == "mac-dmg" {
        return mac(root, &manifest, &output, mode == "mac-dmg");
    }
    let _ = root;
    Err("Unsupported packaging host or mode".into())
}

fn build(root: &Path, output: &Path, target: &str) -> Result<()> {
    run(
        Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
            .args([
                "build",
                "--locked",
                "--release",
                "--bin",
                "stillshot",
                "--target",
                target,
                "--target-dir",
            ])
            .arg(output)
            .arg("--manifest-path")
            .arg(root.join("Cargo.toml"))
            .env("MACOSX_DEPLOYMENT_TARGET", "13.0"),
    )
}

#[cfg(target_os = "macos")]
fn mac(root: &Path, manifest: &Path, output: &Path, dmg: bool) -> Result<()> {
    let staging = tempfile::tempdir()?;
    let target_dir = env::var_os("STILLSHOT_BUILD_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest.join("target"));
    let stage = staging.path().join("Stillshot");
    let app = if dmg {
        stage.join("Stillshot.app")
    } else {
        output.to_owned()
    };
    let contents = app.join("Contents");
    let resources = contents.join("Resources");
    fs::create_dir_all(contents.join("MacOS"))?;
    fs::create_dir_all(&resources)?;
    fs::copy(root.join("LICENSE"), resources.join("LICENSE"))?;
    fs::copy(root.join("Info.plist"), contents.join("Info.plist"))?;
    let iconset = staging.path().join("Stillshot.iconset");
    fs::create_dir(&iconset)?;
    for size in [16, 32, 128, 256, 512] {
        for (scale, suffix) in [(1, ""), (2, "@2x")] {
            let pixels = (size * scale).to_string();
            run(Command::new("/usr/bin/sips")
                .args(["-z", &pixels, &pixels])
                .arg(root.join("Assets/Stillshot.png"))
                .arg("--out")
                .arg(iconset.join(format!("icon_{size}x{size}{suffix}.png")))
                .stdout(std::process::Stdio::null()))?;
        }
    }
    run(Command::new("/usr/bin/iconutil")
        .args(["-c", "icns"])
        .arg(&iconset)
        .arg("-o")
        .arg(resources.join("Stillshot.icns")))?;
    let mut lipo = Command::new("/usr/bin/lipo");
    lipo.arg("-create");
    for target in ["aarch64-apple-darwin", "x86_64-apple-darwin"] {
        build(manifest, &target_dir, target)?;
        lipo.arg(target_dir.join(target).join("release/stillshot"));
    }
    run(lipo.arg("-output").arg(contents.join("MacOS/Stillshot")))?;
    sign(&app)?;
    if dmg {
        for (name, id) in [
            ("Install Stillshot", "org.stillshot.Installer"),
            ("Uninstall Stillshot", "org.stillshot.Uninstaller"),
        ] {
            let bundle = stage.join(format!("{name}.app"));
            run(Command::new("/usr/bin/ditto").arg(&app).arg(&bundle))?;
            let plist = bundle.join("Contents/Info.plist");
            run(Command::new("/usr/libexec/PlistBuddy")
                .args([
                    "-c",
                    &format!("Set CFBundleIdentifier {id}"),
                    "-c",
                    &format!("Set CFBundleName {name}"),
                ])
                .arg(plist))?;
            sign(&bundle)?;
        }
        std::os::unix::fs::symlink("/Applications", stage.join("Applications"))?;
        run(Command::new("/usr/bin/hdiutil")
            .args([
                "create",
                "-format",
                "UDZO",
                "-volname",
                "Stillshot",
                "-srcfolder",
            ])
            .arg(stage)
            .arg(output))?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn sign(path: &Path) -> Result<()> {
    run(Command::new("/usr/bin/codesign")
        .args(["--force", "--sign", "-"])
        .arg(path))?;
    run(Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict"])
        .arg(path))
}

include!("windows_msi.rs.inc");
