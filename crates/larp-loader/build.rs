#[path = "../../tools/macos/arm64ec/guest.rs"]
mod guest;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("TARGET").as_deref() != Ok("arm64ec-pc-windows-msvc") {
        return;
    }
    // These calls receive x64 registers and the title's original return
    // address. lld-link generates only the transitions into our callbacks.
    let mut asm = String::new();
    asm.push_str(&format!(
        include_str!("src/after_x64.s"),
        enter = "vodka_ec_after_enter",
        leave = "vodka_ec_after_leave",
    ));
    asm.push_str(&format!(
        include_str!("src/replay_x64.s"),
        tls_slot = "vodka_ec_replay_TLS_SLOT",
        flag_at = "vodka_ec_replay_FLAG_AT",
        begin = "vodka_ec_replay_begin",
        pass = "vodka_ec_replay_pass",
        restore = "vodka_ec_replay_restore",
        end = "vodka_ec_replay_end",
        end_dirty = "vodka_ec_replay_end_dirty",
    ));
    // The replay test sends an ordinary Win64 call through the real guest
    // thunks, including the register and stack arguments.
    let invoke = ".globl vodka_test_invoke\nvodka_test_invoke:\n    mov r11, rcx\n    jmp rdx";
    guest::link("vodka_loader_x64", &[&asm, invoke]);
}
