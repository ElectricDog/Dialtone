use std::{env, fs, path::PathBuf, process::Command};
/// Icons, plus the name and version that Windows shows for the file.
fn resources() -> String {
    let root = env::var("CARGO_MANIFEST_DIR").expect("Cargo project folder");
    let root = root.replace('\\', "/");
    let mut rc = format!("101 ICON \"{root}/assets/dialtone.ico\"\n");
    // Numbered 200 plus the task's id in src/tasks.rs.
    for (i, name) in ["play", "next", "previous", "like", "mini", "quit"].iter().enumerate() {
        rc += &format!("{} ICON \"{root}/assets/task-{name}.ico\"\n", 201 + i);
    }
    let version = env::var("CARGO_PKG_VERSION").expect("Cargo version");
    let numbers = version.replace('.', ",");
    rc + &format!(
        r#"1 VERSIONINFO
FILEVERSION {numbers},0
PRODUCTVERSION {numbers},0
FILEOS 0x40004
FILETYPE 1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileDescription", "Dialtone"
      VALUE "ProductName", "Dialtone"
      VALUE "OriginalFilename", "Dialtone.exe"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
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
fn main() {
    println!("cargo:rerun-if-changed=assets");
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output folder"));
    let rc = out.join("dialtone.rc");
    fs::write(&rc, resources()).expect("Could not write resources");
    let msvc = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    let file = out.join(if msvc { "icon.res" } else { "icon.o" });
    let status = if msvc {
        Command::new("rc.exe")
            .args(["/nologo", "/fo"])
            .arg(&file)
            .arg(&rc)
            .status()
    } else {
        Command::new(env::var("WINDRES").unwrap_or_else(|_| "x86_64-w64-mingw32-windres".into()))
            .arg("-i")
            .arg(&rc)
            .args(["-O", "coff", "-o"])
            .arg(&file)
            .status()
    };
    assert!(
        status
            .expect("Install Windows SDK rc.exe or MinGW windres")
            .success(),
        "Icon compilation failed"
    );
    println!("cargo:rustc-link-arg-bin=desktop={}", file.display());
}
