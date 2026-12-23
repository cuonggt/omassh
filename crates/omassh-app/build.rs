//! Windows looks for a program's icon, and the name Task Manager gives it,
//! inside the program. The other systems keep both beside it, in a bundle or
//! a desktop entry.
use std::{env, fs, path::Path};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/omassh.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let numbers = ["MAJOR", "MINOR", "PATCH"]
        .map(|part| env::var(format!("CARGO_PKG_VERSION_{part}")).unwrap())
        .join(",");
    let icon = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("assets/omassh.ico")
        .display()
        .to_string()
        .replace('\\', "/");
    // 0x0409 and 1200 say the names below are English, in Unicode.
    let resources = format!(
        r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numbers},0
PRODUCTVERSION {numbers},0
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileDescription", "Omassh"
      VALUE "FileVersion", "{version}"
      VALUE "ProductName", "Omassh"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0409, 1200
  END
END
"#
    );
    let file = Path::new(&env::var("OUT_DIR").unwrap()).join("omassh.rc");
    fs::write(&file, resources).unwrap();
    embed_resource::compile(file, embed_resource::NONE)
        .manifest_optional()
        .unwrap();
}
