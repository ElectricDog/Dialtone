use std::{env, path::PathBuf, process::Command};
fn main() {
    println!("cargo:rerun-if-changed=assets/dialtone.ico");
    println!("cargo:rerun-if-changed=assets/dialtone.rc");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output folder"));
    let msvc = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    let file = out.join(if msvc { "icon.res" } else { "icon.o" });
    let status = if msvc {
        Command::new("rc.exe")
            .args(["/nologo", "/fo"])
            .arg(&file)
            .arg("assets/dialtone.rc")
            .status()
    } else {
        Command::new(env::var("WINDRES").unwrap_or_else(|_| "x86_64-w64-mingw32-windres".into()))
            .args(["-i", "assets/dialtone.rc", "-O", "coff", "-o"])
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
