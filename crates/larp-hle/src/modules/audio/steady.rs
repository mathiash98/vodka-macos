//! Wine can wake a spatial audio writer before a full period fits, especially
//! after a frame hitch. Retry that failure on the writer so the title can
//! keep its stream instead of repeatedly tearing down and rebuilding audio.
//!
//! Adapted from Farhan Akhtar's WinMac work (4481306) via sahib453/WinMac
//! c7590ae, GPL-3.0. See also macbox-gdk-nnmrts cb5d1b9. Only the device
//! passed to the title's initializer is proxied. Other clients in this
//! process keep their own Wine interfaces and method tables.

use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::E_POINTER;
use windows::Win32::Media::Audio::{
    AUDCLNT_E_BUFFER_TOO_LARGE, AudioObjectType, DEVICE_STATE, IAudioFormatEnumerator, IMMDevice,
    IMMDevice_Impl, ISpatialAudioClient, ISpatialAudioClient_Impl, ISpatialAudioObject,
    ISpatialAudioObjectRenderStream, ISpatialAudioObjectRenderStream_Impl,
    ISpatialAudioObjectRenderStreamBase_Impl, WAVEFORMATEX,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CLSCTX, STGM};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::core::{GUID, HRESULT, Interface, PWSTR, Result, implement};

static ENABLED: OnceLock<bool> = OnceLock::new();
static STREAMS: AtomicU64 = AtomicU64::new(0);
static RECOVERED: AtomicU64 = AtomicU64::new(0);
static EXPIRED: AtomicU64 = AtomicU64::new(0);
static FAILED: AtomicU64 = AtomicU64::new(0);
static MAX_WAIT_US: AtomicU64 = AtomicU64::new(0);

/// Count on the writer, log from the periodic report thread instead.
pub(super) fn report() {
    if ENABLED.get() != Some(&true) {
        return;
    }
    let [streams, recovered, expired, failed, max_wait_us] =
        [&STREAMS, &RECOVERED, &EXPIRED, &FAILED, &MAX_WAIT_US].map(|a| a.swap(0, Relaxed));
    if streams | recovered | expired | failed != 0 {
        tracing::info!(streams, recovered, expired, failed, max_wait_us, "macOS spatial audio buffer recovery");
    }
}

/// # Safety
/// A non-null pointer must denote a live IMMDevice for this call.
pub(crate) unsafe fn device(raw: *mut c_void) -> Option<IMMDevice> {
    if !*ENABLED.get_or_init(|| {
        let on = larp_core::host::on_macos() && std::env::var("LARP_MACOS_AUDIO_STEADY").as_deref() == Ok("1");
        if on {
            tracing::info!("LARP_MACOS_AUDIO_STEADY=1: retry full spatial render buffers for up to 40 ms");
        }
        on
    }) {
        return None;
    }
    // SAFETY: null is accepted. Clone the borrowed reference before wrapping.
    let host = unsafe { IMMDevice::from_raw_borrowed(&raw) }?.clone();
    Some(SteadyDevice { host }.into())
}

const RETRY_FOR: Duration = Duration::from_millis(40);
const PAUSE: Duration = Duration::from_millis(1);

fn retry_full(
    mut hr: HRESULT,
    mut begin: impl FnMut() -> HRESULT,
    elapsed: impl Fn() -> Duration,
    mut sleep: impl FnMut(Duration),
) -> HRESULT {
    // Bound the number of calls even if the host clock stalls. Never
    // start a new update after a late wake has consumed the budget.
    for _ in 0..40 {
        if hr != AUDCLNT_E_BUFFER_TOO_LARGE || RETRY_FOR.saturating_sub(elapsed()) < PAUSE {
            break;
        }
        sleep(PAUSE);
        if elapsed() >= RETRY_FOR {
            break;
        }
        hr = begin();
    }
    hr
}

#[implement(IMMDevice, Agile = false)]
struct SteadyDevice {
    host: IMMDevice,
}

impl IMMDevice_Impl for SteadyDevice_Impl {
    fn Activate(&self, iid: *const GUID, context: CLSCTX, params: *const PROPVARIANT, out: *mut *mut c_void) -> Result<()> {
        if iid.is_null() || out.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: the title's GUID, out pointer and parameters, passed to the host's live device.
        unsafe {
            if *iid != ISpatialAudioClient::IID {
                return (Interface::vtable(&self.host).Activate)(Interface::as_raw(&self.host), iid, context, params, out).ok();
            }
            *out = std::ptr::null_mut();
            let client: ISpatialAudioClient = self.host.Activate(context, (!params.is_null()).then_some(params))?;
            let wrapped: ISpatialAudioClient = SteadyClient { host: client }.into();
            *out = wrapped.into_raw();
        }
        Ok(())
    }
    fn OpenPropertyStore(&self, access: STGM) -> Result<IPropertyStore> {
        // SAFETY: a plain call on the host's live device.
        unsafe { self.host.OpenPropertyStore(access) }
    }
    fn GetId(&self) -> Result<PWSTR> {
        // SAFETY: as above.
        unsafe { self.host.GetId() }
    }
    fn GetState(&self) -> Result<DEVICE_STATE> {
        // SAFETY: as above.
        unsafe { self.host.GetState() }
    }
}

#[implement(ISpatialAudioClient, Agile = false)]
struct SteadyClient {
    host: ISpatialAudioClient,
}

impl ISpatialAudioClient_Impl for SteadyClient_Impl {
    fn GetStaticObjectPosition(&self, kind: AudioObjectType, x: *mut f32, y: *mut f32, z: *mut f32) -> Result<()> {
        // SAFETY: the title's out pointers, passed to the host's live client.
        unsafe { self.host.GetStaticObjectPosition(kind, x, y, z) }
    }
    fn GetNativeStaticObjectTypeMask(&self) -> Result<AudioObjectType> {
        // SAFETY: a plain call on the host's live client.
        unsafe { self.host.GetNativeStaticObjectTypeMask() }
    }
    fn GetMaxDynamicObjectCount(&self) -> Result<u32> {
        // SAFETY: as above.
        unsafe { self.host.GetMaxDynamicObjectCount() }
    }
    fn GetSupportedAudioObjectFormatEnumerator(&self) -> Result<IAudioFormatEnumerator> {
        // SAFETY: as above.
        unsafe { self.host.GetSupportedAudioObjectFormatEnumerator() }
    }
    fn GetMaxFrameCount(&self, format: *const WAVEFORMATEX) -> Result<u32> {
        // SAFETY: the title's format, passed on.
        unsafe { self.host.GetMaxFrameCount(format) }
    }
    fn IsAudioObjectFormatSupported(&self, format: *const WAVEFORMATEX) -> Result<()> {
        // SAFETY: as above.
        unsafe { self.host.IsAudioObjectFormatSupported(format) }
    }
    fn IsSpatialAudioStreamAvailable(&self, stream: *const GUID, params: *const PROPVARIANT) -> Result<()> {
        // SAFETY: the title's GUID and parameters, passed on.
        unsafe { self.host.IsSpatialAudioStreamAvailable(stream, (!params.is_null()).then_some(params)) }
    }
    fn ActivateSpatialAudioStream(&self, params: *const PROPVARIANT, iid: *const GUID, out: *mut *mut c_void) -> Result<()> {
        if iid.is_null() || out.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: the title's parameters go to the host's live client; the stream it makes is wrapped and
        // handed out as the interface the title asked for.
        unsafe {
            if *iid != ISpatialAudioObjectRenderStream::IID {
                return (Interface::vtable(&self.host).ActivateSpatialAudioStream)(
                    Interface::as_raw(&self.host), params, iid, out,
                ).ok();
            }
            *out = std::ptr::null_mut();
            let stream: ISpatialAudioObjectRenderStream = self.host.ActivateSpatialAudioStream(params)?;
            STREAMS.fetch_add(1, Relaxed);
            let wrapped: ISpatialAudioObjectRenderStream = SteadyStream { host: stream }.into();
            *out = wrapped.into_raw();
            Ok(())
        }
    }
}

#[implement(ISpatialAudioObjectRenderStream, Agile = false)]
struct SteadyStream {
    host: ISpatialAudioObjectRenderStream,
}

impl ISpatialAudioObjectRenderStreamBase_Impl for SteadyStream_Impl {
    fn GetAvailableDynamicObjectCount(&self) -> Result<u32> {
        // SAFETY: a plain call on the host's live stream.
        unsafe { self.host.GetAvailableDynamicObjectCount() }
    }
    fn GetService(&self, iid: *const GUID, out: *mut *mut c_void) -> Result<()> {
        // SAFETY: the title's GUID and out pointer, passed on.
        unsafe {
            (self.host.vtable().base__.GetService)(self.host.as_raw(), iid, out).ok()
        }
    }
    fn Start(&self) -> Result<()> {
        // SAFETY: as above.
        unsafe { self.host.Start() }
    }
    fn Stop(&self) -> Result<()> {
        // SAFETY: as above.
        unsafe { self.host.Stop() }
    }
    fn Reset(&self) -> Result<()> {
        // SAFETY: as above.
        unsafe { self.host.Reset() }
    }
    fn BeginUpdatingAudioObjects(&self, available: *mut u32, frames: *mut u32) -> Result<()> {
        // SAFETY: begin is synchronous. A full buffer leaves no update
        // outstanding, and both title outputs remain live through retries.
        let begin = || unsafe {
            (self.host.vtable().base__.BeginUpdatingAudioObjects)(self.host.as_raw(), available, frames)
        };
        let first = begin();
        if first != AUDCLNT_E_BUFFER_TOO_LARGE {
            return first.ok();
        }

        let start = Instant::now();
        let result = retry_full(first, begin, || start.elapsed(), std::thread::sleep);
        MAX_WAIT_US.fetch_max(start.elapsed().as_micros() as u64, Relaxed);
        if result == AUDCLNT_E_BUFFER_TOO_LARGE {
            EXPIRED.fetch_add(1, Relaxed);
        } else if result.is_ok() {
            RECOVERED.fetch_add(1, Relaxed);
        } else {
            FAILED.fetch_add(1, Relaxed);
        }
        result.ok()
    }
    fn EndUpdatingAudioObjects(&self) -> Result<()> {
        // SAFETY: a plain call on the host's live stream.
        unsafe { self.host.EndUpdatingAudioObjects() }
    }
}

impl ISpatialAudioObjectRenderStream_Impl for SteadyStream_Impl {
    fn ActivateSpatialAudioObject(&self, kind: AudioObjectType) -> Result<ISpatialAudioObject> {
        // SAFETY: a plain call on the host's live stream.
        unsafe { self.host.ActivateSpatialAudioObject(kind) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use windows::Win32::Foundation::{E_NOTIMPL, S_OK};
    use windows::Win32::Media::Audio::{AUDCLNT_E_DEVICE_INVALIDATED, ISpatialAudioObjectRenderStreamBase};
    use windows::core::IUnknown;

    #[test]
    fn only_a_full_period_is_retried_and_a_changed_result_stops_the_loop() {
        for result in [S_OK, AUDCLNT_E_DEVICE_INVALIDATED] {
            let got = retry_full(result, || unreachable!(), || unreachable!(), |_| unreachable!());
            assert_eq!(got, result);
            let time = Cell::new(Duration::ZERO);
            let mut sequence = [AUDCLNT_E_BUFFER_TOO_LARGE, result].into_iter();
            let got = retry_full(
                AUDCLNT_E_BUFFER_TOO_LARGE,
                || sequence.next().unwrap(),
                || time.get(),
                |d| time.set(time.get() + d),
            );
            assert_eq!(got, result);
            assert_eq!(time.get(), Duration::from_millis(2));
        }
    }

    #[test]
    fn a_late_wake_or_stalled_clock_cannot_spin_on_a_permanently_full_buffer() {
        let time = Cell::new(Duration::ZERO);
        let got = retry_full(
            AUDCLNT_E_BUFFER_TOO_LARGE,
            || unreachable!(),
            || time.get(),
            |_| time.set(RETRY_FOR),
        );
        assert_eq!(got, AUDCLNT_E_BUFFER_TOO_LARGE);
        let mut calls = 0;
        let got = retry_full(
            AUDCLNT_E_BUFFER_TOO_LARGE,
            || {
                calls += 1;
                AUDCLNT_E_BUFFER_TOO_LARGE
            },
            || Duration::ZERO,
            |_| {},
        );
        assert_eq!(got, AUDCLNT_E_BUFFER_TOO_LARGE);
        assert_eq!(calls, 40);
    }

    #[implement(ISpatialAudioObjectRenderStream, Agile = false)]
    struct FakeStream;

    impl ISpatialAudioObjectRenderStreamBase_Impl for FakeStream_Impl {
        fn GetAvailableDynamicObjectCount(&self) -> Result<u32> { Ok(3) }
        fn GetService(&self, _: *const GUID, _: *mut *mut c_void) -> Result<()> { Err(E_NOTIMPL.into()) }
        fn Start(&self) -> Result<()> { Ok(()) }
        fn Stop(&self) -> Result<()> { Ok(()) }
        fn Reset(&self) -> Result<()> { Ok(()) }
        fn BeginUpdatingAudioObjects(&self, available: *mut u32, frames: *mut u32) -> Result<()> {
            // SAFETY: the test owns both output slots through this call.
            unsafe { (*available, *frames) = (3, 256) };
            Ok(())
        }
        fn EndUpdatingAudioObjects(&self) -> Result<()> { Ok(()) }
    }

    impl ISpatialAudioObjectRenderStream_Impl for FakeStream_Impl {
        fn ActivateSpatialAudioObject(&self, _: AudioObjectType) -> Result<ISpatialAudioObject> {
            Err(E_NOTIMPL.into())
        }
    }

    #[test]
    fn stream_and_base_share_identity_and_forward_the_host_outputs() {
        let stream: ISpatialAudioObjectRenderStream = SteadyStream { host: FakeStream.into() }.into();
        let base: ISpatialAudioObjectRenderStreamBase = stream.cast().unwrap();
        assert_eq!(stream.cast::<IUnknown>().unwrap().as_raw(), base.cast::<IUnknown>().unwrap().as_raw());
        assert!(stream.cast::<IMMDevice>().is_err());
        drop(stream);
        let (mut available, mut frames) = (0, 0);
        // SAFETY: base now owns the proxy; both outputs are live.
        unsafe {
            base.BeginUpdatingAudioObjects(&mut available, &mut frames).unwrap();
            base.EndUpdatingAudioObjects().unwrap();
        }
        assert_eq!((available, frames), (3, 256));
    }
}
