use std::{env, path::PathBuf, process::Command};

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    println!("cargo:rerun-if-changed=assets/snownote.rc");
    println!("cargo:rerun-if-changed=assets/snownote.ico");
    let resource =
        PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory")).join("snownote.res");
    let status = Command::new("rc.exe")
        .arg("/nologo")
        .arg("/fo")
        .arg(&resource)
        .arg("assets/snownote.rc")
        .status()
        .expect("Windows SDK resource compiler (rc.exe) must be on PATH");
    assert!(
        status.success(),
        "could not compile SnowNote's icon resource"
    );
    println!("cargo:rustc-link-arg-bin=SnowNote={}", resource.display());
}
