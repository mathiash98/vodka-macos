//! Device-side lock table for WinMac's emulation of 64-bit image atomics.
//! Dedicated root UAV, independent of title memory and the RT buffers.
use std::sync::OnceLock;

use larp_shader::emit::{ATOMIC_LOCKS, ATOMIC_LOCKS_GAVE_UP_AT, SLOT_ATOMIC_LOCKS};
use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use crate::host::{self, HostList};

const BYTES: u32 = ATOMIC_LOCKS_GAVE_UP_AT + 4;
const _: () = {
    assert!(ATOMIC_LOCKS.is_power_of_two());
    assert!(ATOMIC_LOCKS_GAVE_UP_AT == 4 * ATOMIC_LOCKS);
    assert!(SLOT_ATOMIC_LOCKS > crate::rt::SLOT_POOL);
};

// Use one table for every list, including concurrent compute and graphics.
// Only the shader may touch the mapped words after initialization.
fn create() -> Option<(ID3D12Resource, u64)> {
    let (buffer, data) = host::host()?.shared_buffer(crate::hostmem::Pool::Bind, u64::from(BYTES))?;
    host::name(&buffer, || "Metal image atomic locks".into());
    // SAFETY: this is a fresh, CPU-mapped UAV with BYTES bytes, unpublished
    // until the OnceLock below is initialized. The resource remains alive.
    let address = unsafe {
        std::ptr::write_bytes(data, 0, BYTES as usize);
        buffer.GetGPUVirtualAddress()
    };
    if address == 0 {
        return None;
    }
    tracing::info!(slot = SLOT_ATOMIC_LOCKS, locks = ATOMIC_LOCKS, "Metal: emulating 64-bit image atomics with 32-bit locks");
    Some((buffer, address))
}

pub(crate) fn address(list: &HostList) -> Option<u64> {
    static TABLE: OnceLock<Option<(ID3D12Resource, u64)>> = OnceLock::new();
    let (buffer, address) = TABLE.get_or_init(|| {
        let table = create();
        if table.is_none() {
            tracing::error!("Metal: failed to allocate lock UAV for 64-bit image atomics");
        }
        table
    }).as_ref()?;
    list.keep(buffer);
    Some(*address)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_atomic_slot_is_private() {
        assert!(!crate::rt::is_positions_slot(SLOT_ATOMIC_LOCKS));
        assert_ne!(SLOT_ATOMIC_LOCKS, larp_shader::emit::SLOT_FAULTS);
        assert_ne!(SLOT_ATOMIC_LOCKS, larp_shader::emit::sites::SLOT_RT_COUNTS);
        assert_eq!(larp_shader::emit::root_dwords_of(0, &[], &[], &[SLOT_ATOMIC_LOCKS], 0), 2);
    }
}
