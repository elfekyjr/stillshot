// WiX authoring emitted by the Rust packager. Windows Installer owns the files,
// shortcut, upgrade transaction, and Installed Apps registration.
const UPGRADE: &str = "9FA9AFD0-5188-4BDB-957B-323B2CAA049F";

fn windows_msi(executable: &Path, output: &Path) -> Result<()> {
    let staging = tempfile::tempdir()?;
    let dir = staging.path();
    fs::copy(executable, dir.join("Stillshot.exe"))?;
    let native = cfg!(windows);
    let ui = if native {
        let license = include_str!("../../../LICENSE");
        let license = license
            .replace('\\', "\\\\")
            .replace('{', "\\{")
            .replace('}', "\\}")
            .replace('\n', "\\par\n");
        fs::write(
            dir.join("License.rtf"),
            format!("{{\\rtf1\\ansi {license}}}"),
        )?;
        r#"<UIRef Id="WixUI_Minimal"/><WixVariable Id="WixUILicenseRtf" Value="License.rtf"/>"#
    } else {
        ""
    };
    let properties = if native {
        ""
    } else {
        r#"<Property Id="ARPNOMODIFY" Value="1"/>"#
    };
    let version = env!("CARGO_PKG_VERSION");
    let authoring = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Wix xmlns="http://schemas.microsoft.com/wix/2006/wi">
  <Product Id="*" Name="Stillshot" Language="1033" Version="{version}" Manufacturer="ElfekyJr" UpgradeCode="{UPGRADE}">
    <Package InstallerVersion="500" Compressed="yes" InstallScope="perMachine"/>
    <MajorUpgrade DowngradeErrorMessage="A newer version of Stillshot is already installed."/>
    <Media Id="1" Cabinet="Stillshot.cab" EmbedCab="yes"/>
    {properties}
    <Directory Id="TARGETDIR" Name="SourceDir">
      <Directory Id="ProgramFiles64Folder">
        <Directory Id="INSTALLFOLDER" Name="Stillshot">
          <Component Id="StillshotExecutable" Guid="0C62834C-A7E6-443E-87FE-E5EC3134F935" Win64="yes">
            <File Id="StillshotExe" Name="Stillshot.exe" Source="Stillshot.exe" KeyPath="yes">
              <Shortcut Id="StartStillshot" Directory="ProgramMenuFolder" Name="Stillshot"
                        WorkingDirectory="INSTALLFOLDER" Advertise="yes"/>
            </File>
          </Component>
        </Directory>
      </Directory>
      <Directory Id="ProgramMenuFolder"/>
    </Directory>
    <Feature Id="Main" Title="Stillshot" Level="1">
      <ComponentRef Id="StillshotExecutable"/>
    </Feature>
    {ui}
  </Product>
</Wix>
"#
    );
    fs::write(dir.join("Stillshot.wxs"), authoring)?;
    if native {
        let wix = env::var_os("WIX")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\WiX Toolset v3.14"));
        let bin = wix.join("bin");
        run(Command::new(bin.join("candle.exe")).current_dir(dir).args([
            "-arch",
            "x64",
            "Stillshot.wxs",
        ]))?;
        run(Command::new(bin.join("light.exe"))
            .current_dir(dir)
            .args(["-ext", "WixUIExtension", "-out"])
            .arg(output)
            .arg("Stillshot.wixobj"))
    } else {
        run(Command::new("wixl")
            .current_dir(dir)
            .args(["-a", "x64", "-o"])
            .arg(output)
            .arg("Stillshot.wxs"))
    }
}

#[cfg(all(test, windows))]
#[test]
#[ignore = "installs and removes a test package on a disposable elevated Windows runner"]
fn windows_live_msi_install_and_uninstall() {
    let scratch = tempfile::tempdir().unwrap();
    let msi = scratch.path().join("Stillshot.msi");
    let installed =
        PathBuf::from(env::var_os("ProgramFiles").unwrap()).join("Stillshot/Stillshot.exe");
    assert!(!installed.exists(), "use a clean Windows test machine");
    windows_msi(&env::current_exe().unwrap(), &msi).unwrap();
    let msiexec = PathBuf::from(env::var_os("SystemRoot").unwrap()).join("System32/msiexec.exe");
    let operation = |verb, log: &str| {
        let path = scratch.path().join(log);
        let status = Command::new(&msiexec)
            .arg(verb)
            .arg(&msi)
            .args(["/qn", "/norestart", "/l*v"])
            .arg(&path)
            .status()
            .unwrap();
        if !status.success() {
            if let Ok(bytes) = fs::read(path) {
                let text = String::from_utf8_lossy(&bytes).replace('\0', "");
                let tail: Vec<_> = text.lines().rev().take(35).collect();
                eprintln!("{tail:?}");
            }
            panic!("Windows Installer returned {status}");
        }
    };
    operation("/i", "install.log");
    let installed_ok = installed.is_file();
    operation("/x", "uninstall.log");
    assert!(installed_ok);
    assert!(!installed.exists());
    println!(
        "MSI installed into Program Files and removed its executable using Windows Installer."
    );
}
