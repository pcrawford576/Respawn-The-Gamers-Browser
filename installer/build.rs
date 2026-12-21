//! Puts the built respawn.exe inside the installer, reads the version from tauri.conf.json,
//! and gives the installer Respawn's icon and its Windows manifest.
use std::path::{Path, PathBuf};

fn main() {
    let here = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = here.parent().unwrap().to_path_buf();

    // 1. The app to install. RESPAWN_EXE can point somewhere else (GitHub uses the signed copy).
    println!("cargo:rerun-if-env-changed=RESPAWN_EXE");
    let exe = std::env::var("RESPAWN_EXE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| root.join("src-tauri").join("target").join("release").join("respawn.exe"));
    if !exe.is_file() {
        panic!(
            "\n\nrespawn.exe not found at {}\nBuild Respawn first:  cd src-tauri; cargo tauri build --no-bundle\n\n",
            exe.display()
        );
    }
    let exe = exe.canonicalize().unwrap();
    println!("cargo:rerun-if-changed={}", exe.display());
    println!("cargo:rustc-env=RESPAWN_EXE_PATH={}", exe.display());

    // 2. Version, so the installer says "Install Respawn 0.1.7".
    let conf = root.join("src-tauri").join("tauri.conf.json");
    println!("cargo:rerun-if-changed={}", conf.display());
    let text = std::fs::read_to_string(&conf).expect("read tauri.conf.json");
    let version = find_version(&text).expect("\"version\" in tauri.conf.json");
    println!("cargo:rustc-env=RESPAWN_VERSION={version}");

    // 3. Icon + manifest (Windows only).
    if std::env::var("CARGO_CFG_WINDOWS").is_ok() {
        let icon = root.join("src-tauri").join("icons").join("icon.ico");
        let manifest = here.join("setup.manifest");
        println!("cargo:rerun-if-changed={}", icon.display());
        println!("cargo:rerun-if-changed={}", manifest.display());
        let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("setup.rc");
        let rc = format!(
            "1 ICON \"{}\"\n1 24 \"{}\"\n{}",
            rc_path(&icon),
            rc_path(&manifest),
            version_info(&version)
        );
        std::fs::write(&out, rc).unwrap();
        embed_resource::compile(&out, embed_resource::NONE).manifest_required().unwrap();
    }
}

fn find_version(json: &str) -> Option<String> {
    let i = json.find("\"version\"")?;
    let rest = &json[i + 9..];
    let start = rest.find('"')? + 1;
    let end = start + rest[start..].find('"')?;
    Some(rest[start..end].to_string())
}

fn rc_path(p: &Path) -> String {
    p.display().to_string().replace('\\', "\\\\")
}

fn version_info(v: &str) -> String {
    let mut n: Vec<u32> = v.split('.').map(|x| x.parse().unwrap_or(0)).collect();
    n.resize(4, 0);
    let comma = format!("{},{},{},{}", n[0], n[1], n[2], n[3]);
    format!(
        r#"1 VERSIONINFO
FILEVERSION {comma}
PRODUCTVERSION {comma}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "Respawn"
      VALUE "FileDescription", "Respawn Setup"
      VALUE "FileVersion", "{v}"
      VALUE "ProductName", "Respawn - The Gamers Browser"
      VALUE "ProductVersion", "{v}"
      VALUE "OriginalFilename", "respawn-setup.exe"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    )
}
