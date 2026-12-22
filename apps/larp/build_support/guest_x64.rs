//! x64 Rust expands these templates with sym operands. Supply the same
//! names as COFF symbols when the host callbacks are ARM64EC.
use std::fmt::Write;

#[path = "../../../tools/macos/arm64ec/guest.rs"]
mod guest;

pub fn link() {
    let mut asm = String::new();
    asm.push_str(&format!(
        include_str!("../src/track_x64.s"),
        cell = "vodka_ec_subrender_track_cell",
        view = "vodka_ec_subrender_shadow_view",
    ));
    asm.push_str(&format!(
        include_str!("../src/lighting_x64.s"),
        on_3f = "vodka_ec_subrender_on_light_at_3f",
        on_5120 = "vodka_ec_subrender_on_light_at_5120",
        on_49 = "vodka_ec_subrender_on_light_at_49",
        on_63b4 = "vodka_ec_subrender_on_light_at_63b4",
        on_p11_58 = "vodka_ec_subrender_on_p11_at_58",
        on_p11_6d = "vodka_ec_subrender_on_p11_at_6d",
        marker_target = "LIGHT_MARKER_TARGET",
        target_5120 = "LIGHT_5120_TARGET",
        target_63b4 = "LIGHT_63B4_TARGET",
        resume_3f = "LIGHT_3F_RESUME",
        resume_5120 = "LIGHT_5120_RESUME",
        resume_49 = "LIGHT_49_RESUME",
        resume_63b4 = "LIGHT_63B4_RESUME",
        resume_p11_58 = "P11_58_RESUME",
        resume_p11_6d = "P11_6D_RESUME",
    ));
    asm.push_str("\n.globl first_person_select\nfirst_person_select:\n");
    asm.push_str(&format!(
        include_str!("../src/camera_x64.s"),
        selecting = "vodka_ec_hooks_first_person_selecting",
        original = "vodka_ec_hooks_FIRST_PERSON_SELECT"
    ));
    for (name, orig, scale) in [
        (
            "ped_desired_scale_hook",
            "ORIG_PED_DESIRED_SCALE",
            "HOOK_CROWD_CAP",
        ),
        ("ped_density_hook", "ORIG_PED_DENSITY", "HOOK_CROWD"),
        (
            "ped_scenario_density_hook",
            "ORIG_PED_SCENARIO_DENSITY",
            "HOOK_CROWD",
        ),
        (
            "vehicle_density_hook",
            "ORIG_VEHICLE_DENSITY",
            "HOOK_TRAFFIC",
        ),
        (
            "vehicle_parked_density_hook",
            "ORIG_VEHICLE_PARKED_DENSITY",
            "HOOK_TRAFFIC",
        ),
    ] {
        writeln!(asm, ".globl {name}\n{name}:").unwrap();
        asm.push_str(&format!(
            include_str!("../src/density_x64.s"),
            orig = format_args!("vodka_ec_hooks_{orig}"),
            scale = format_args!("vodka_ec_hooks_{scale}"),
        ));
    }
    guest::link(
        "vodka_app_x64",
        &[&asm, include_str!("../src/light_tests_x64.s")],
    );
}
