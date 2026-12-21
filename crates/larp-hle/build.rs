#[path = "../../tools/macos/arm64ec/guest.rs"]
mod guest;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("TARGET").as_deref() != Ok("arm64ec-pc-windows-msvc") {
        return;
    }
    guest::link(
        "vodka_hle_x64",
        &[
            include_str!("src/modules/waits_x64.s"),
            include_str!("src/modules/float_x64.s"),
        ],
    );
}
