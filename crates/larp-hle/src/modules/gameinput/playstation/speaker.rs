//! The DualSense's audio route while its speaker plays (`haptics::padspeaker`).
//!
//! The haptics player asks for the speaker ([`want`]); each pad's reader
//! thread sends the route with its next output report and keeps what the pad
//! took in a [`PadRoute`]. Only a report that went out counts
//! ([`confirmed`]): an open 4-channel endpoint does not show that the pad
//! plays anything on its speaker.
//!
//! HID cannot read a pad's route back, so what is restored is the one a pad
//! starts with (path 0, no preamp gain), and only on a pad routed from here.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

static WANTED: AtomicBool = AtomicBool::new(false);
/// The DualSense pads being read, and how many of them took the speaker route.
static PADS: AtomicUsize = AtomicUsize::new(0);
static ROUTED: AtomicUsize = AtomicUsize::new(0);

/// Asks for the speaker route, or for the pads' own; true when that changed.
pub(in crate::modules::gameinput) fn want(on: bool) -> bool {
    WANTED.swap(on, Ordering::AcqRel) != on
}

/// The speaker is wanted and every DualSense took the route. All of them, as
/// nothing here tells which of several pads the audio endpoint belongs to.
pub(in crate::modules::gameinput) fn confirmed() -> bool {
    let pads = PADS.load(Ordering::Acquire);
    WANTED.load(Ordering::Acquire) && pads > 0 && ROUTED.load(Ordering::Acquire) == pads
}

/// One pad's route, held by its reader thread while it reads the pad.
pub(in crate::modules::gameinput) struct PadRoute {
    dualsense: bool,
    /// The route the pad has: the speaker's, its own, or unknown after a
    /// report that may not have arrived.
    sent: Option<bool>,
    routed: bool,
}

impl PadRoute {
    pub(in crate::modules::gameinput) fn new(dualsense: bool) -> Self {
        if dualsense {
            PADS.fetch_add(1, Ordering::AcqRel);
        }
        Self {
            dualsense,
            sent: Some(false),
            routed: false,
        }
    }

    /// The route the pad's next report has to carry, if any.
    pub(in crate::modules::gameinput) fn pending(&self) -> Option<bool> {
        let want = WANTED.load(Ordering::Acquire);
        (self.dualsense && self.sent != Some(want)).then_some(want)
    }

    /// A report carrying `route` went out.
    pub(in crate::modules::gameinput) fn written(&mut self, route: Option<bool>) {
        if let Some(on) = route {
            self.sent = Some(on);
            self.count(on);
        }
    }

    /// A report (carrying `route`, if any) did not go out, or the pad went
    /// quiet: no longer confirmed, and sent again. The report may have
    /// arrived all the same, so a route tried counts as unknown.
    pub(in crate::modules::gameinput) fn lost(&mut self, route: Option<bool>) {
        if self.sent != Some(false) || route == Some(true) {
            self.sent = None;
        }
        self.count(false);
    }

    /// The pad may still be on the speaker route: restore it before leaving.
    pub(in crate::modules::gameinput) fn needs_restore(&self) -> bool {
        self.sent != Some(false)
    }

    fn count(&mut self, on: bool) {
        if self.routed != on {
            self.routed = on;
            if on {
                ROUTED.fetch_add(1, Ordering::AcqRel);
            } else {
                ROUTED.fetch_sub(1, Ordering::AcqRel);
            }
        }
    }
}

impl Drop for PadRoute {
    fn drop(&mut self) {
        self.count(false);
        if self.dualsense {
            PADS.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

/// Puts the speaker's route, or the pad's own, into a finished DualSense
/// output report (the values Linux uses without headphones).
pub(in crate::modules::gameinput) fn apply(report: &mut [u8], bluetooth: bool, on: bool) {
    let common = if bluetooth { 3 } else { 1 };
    if report.len() <= common + 37 || (bluetooth && report.len() < 78) {
        return;
    }
    report[common] |= 0x80; // audio control valid
    report[common + 1] |= 0x80; // audio control 2 valid
    if on {
        report[common] |= 0x20; // speaker volume valid
        report[common + 5] = 0x64; // speaker volume
        report[common + 7] = 0x30; // right channel to the speaker, headphones muted
        report[common + 37] = 0x02; // speaker preamp +6 dB
    } else {
        report[common + 7] = 0; // both channels to the headphones, none to the speaker
        report[common + 37] = 0;
    }
    if bluetooth {
        let crc = super::crc32(&[&[0xA2], &report[..74]]);
        report[74..78].copy_from_slice(&crc.to_le_bytes());
    }
}
