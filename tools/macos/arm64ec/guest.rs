//! Cross-assemble guest entry points outside rustc's ARM64EC code generator.
//! Keep independent objects in an x64 archive. lld-link only pulls entries
//! referenced by the final binary, so test fixtures stay out of play builds.
use std::env;
use std::path::PathBuf;
use std::process::Command;

pub fn link(name: &str, sources: &[&str]) {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    println!("cargo:rerun-if-env-changed=VODKA_X64_CLANG");
    println!("cargo:rerun-if-env-changed=AR_arm64ec_pc_windows_msvc");
    let clang = env::var_os("VODKA_X64_CLANG").unwrap_or_else(|| "clang".into());
    let lib = env::var_os("AR_arm64ec_pc_windows_msvc").unwrap_or_else(|| "llvm-lib".into());
    let mut archive = Command::new(lib);
    archive
        .current_dir(&out)
        .arg("-machine:x64")
        .arg(format!("-out:{name}.lib"));
    for (i, asm) in sources.iter().enumerate() {
        let source = out.join(format!("{name}_{i}.s"));
        let object = format!("{name}_{i}.obj");
        std::fs::write(&source, format!(".intel_syntax noprefix\n.text\n{asm}\n"))
            .expect("write guest assembly");
        let status = Command::new(&clang)
            .args(["--target=x86_64-pc-windows-msvc", "-c"])
            .arg(source)
            .arg("-o")
            .arg(out.join(&object))
            .status()
            .expect("run clang to assemble x64 guest hooks");
        assert!(status.success(), "failed to assemble {object}");
        archive.arg(object);
    }
    assert!(
        archive.status().expect("run llvm-lib").success(),
        "failed to archive {name}"
    );
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static:-bundle={name}");
}
