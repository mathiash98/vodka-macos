// Stand in for an installed stub. Let the compiler lay out a real Win64
// call, including a floating point argument and all eight stack words.
#[cfg(target_arch = "arm64ec")]
unsafe extern "C" {
    #[link_name = "vodka_test_invoke"]
    pub(crate) fn invoke(
        _: usize, _: unsafe extern "C" fn(), _: f64, _: u64,
        _: u64, _: u64, _: u64, _: u64, _: u64, _: u64, _: u64, _: u64,
    ) -> f64;
}

#[cfg(not(target_arch = "arm64ec"))]
#[unsafe(naked)]
pub(crate) unsafe extern "C" fn invoke(
    _: usize, _: unsafe extern "C" fn(), _: f64, _: u64,
    _: u64, _: u64, _: u64, _: u64, _: u64, _: u64, _: u64, _: u64,
) -> f64 {
    std::arch::naked_asm!("mov r11, rcx", "jmp rdx");
}
