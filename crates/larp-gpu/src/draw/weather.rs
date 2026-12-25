//! D3DMetal weather particle workaround. Only the known weather programs
//! read the title's R32_UINT slots with rawBufferLoad/rawBufferStore.
//! The update also leaves a zero instance count in the indirect draw.
//! Carry its live count to Sort and to the matching indirect draw.

use super::{HostList, HostPipeline, Lookup, ResourceType, Root, RootType, State, This, View};
use crate::askwhy::{Ask, Who};
use crate::barriers::{Wait, wait_for_copy};
use crate::pipeline::{WeatherParticles, weather_particles};
use crate::shadow::{self, Shadow, UploadUnavailable};
use std::sync::{Arc, Mutex, Weak};

/// The draw can be recorded on another list. Publish both addresses together
/// and check the backing copies on use so a reused address cannot redirect
/// the GPU copy to an unrelated resource. Don't hold either resource open.
#[derive(Clone)]
pub(super) struct Count {
    count: u64,
    args: u64,
    count_len: u64,
    args_len: u64,
    from: Weak<Shadow>,
    to: Weak<Shadow>,
}

static LATEST: Mutex<Option<Count>> = Mutex::new(None);

impl Count {
    fn copy(&self, list: &HostList, draw: Option<&Arc<Shadow>>) {
        let Some(from) = self.from.upgrade().or_else(|| shadow::find(self.count, self.count_len)) else {
            return;
        };
        let Some(to) = draw
            .cloned()
            .or_else(|| self.to.upgrade())
            .or_else(|| shadow::find(self.args, self.args_len))
        else {
            return;
        };
        if !shadow::find(self.count, self.count_len).is_some_and(|now| Arc::ptr_eq(&now, &from)) {
            return;
        }
        if draw.is_none() && !shadow::find(self.args, self.args_len).is_some_and(|now| Arc::ptr_eq(&now, &to)) {
            return;
        }
        if from.left(self.count) < 4 || to.left(self.args) < 8 {
            return;
        }
        let src = from.offset(self.count);
        let dst = to.offset(self.args) + 4;
        let same_buffer = from.buffer == to.buffer;
        // D3D12/Metal allow CopyBufferRegion within one buffer as long as the
        // 4-byte source and destination ranges do not overlap.
        if same_buffer && src.abs_diff(dst) < 4 {
            return;
        }
        if from.only_held() {
            from.owned_use(list, self.count, 4, Ask::sized(Who::CopySource, 4));
        } else {
            from.refresh(list, self.count, 4, Ask::sized(Who::CopySource, 4));
        }
        if to.only_held() {
            to.owned_use(list, self.args + 4, 4, Ask::sized(Who::CopyDest, 4));
        } else {
            to.refresh(list, self.args + 4, 4, Ask::sized(Who::CopyDest, 4));
        }
        to.gpu_writes(list, self.args + 4, 4);
        wait_for_copy(list, Wait::CopyBefore, &from.buffer, Some(&to.buffer));
        list.note_gpu_work();
        // SAFETY: an open list holds both live copies, checked to cover the
        // count and the second dword of the arguments, without overlap.
        unsafe { list.list.CopyBufferRegion(&to.buffer, dst, &from.buffer, src, 4) };
        wait_for_copy(list, Wait::CopyAfter, &from.buffer, Some(&to.buffer));
        if draw.is_some() {
            static LOGGED_DRAW_COPY: std::sync::Once = std::sync::Once::new();
            LOGGED_DRAW_COPY.call_once(|| {
                tracing::debug!(
                    count = format_args!("{:#x}", self.count),
                    args = format_args!("{:#x}", self.args),
                    same_buffer,
                    src,
                    dst,
                    "weather particles: executed CopyBufferRegion into indirect draw args"
                );
            });
        }
    }
}

impl State {
    fn weather_count(&self, p: &HostPipeline) -> Option<Count> {
        let (mut count, mut args) = (None, None);
        for stage in &p.stages {
            for u in stage.translated().used.iter().filter(|u| matches!(u.root, RootType::Table | RootType::Other(_))) {
                if !matches!(u.kind, ResourceType::Srv | ResourceType::Uav) {
                    continue;
                }
                let &Root::Table(table) = self.roots_ref(true).get(usize::from(u.slot))? else { return None };
                let heap = self.heap_of(table)?;
                let handle = table.checked_add(u64::from(u.table_offset_dwords) * 4)?;
                if heap.samplers() || heap.handle(heap.index(handle)?)? != handle {
                    return None;
                }
                let view = crate::descriptor::view(handle)?;
                let (addr, size, _) = crate::descriptor::host::weather_buffer(&view, u.kind == ResourceType::Uav)?;
                let slot = match u.kind {
                    ResourceType::Srv if size >= 4 => &mut count,
                    ResourceType::Uav if size >= 8 => &mut args,
                    _ => return None,
                };
                // Never guess which of two distinct buffers to overwrite.
                if slot.replace((addr, size)).is_some_and(|prev| prev != (addr, size)) {
                    return None;
                }
            }
        }
        let ((count, count_len), (args, args_len)) = (count?, args?);
        let from = shadow::find(count, count_len)?;
        let to = shadow::find(args, args_len)?;
        if from.left(count) < count_len || to.left(args) < args_len {
            return None;
        }
        Some(Count { count, args, count_len, args_len, from: Arc::downgrade(&from), to: Arc::downgrade(&to) })
    }

    pub(super) fn weather_dispatch(&mut self, list: &HostList, p: &HostPipeline) {
        match weather_particles(self.pipeline as This) {
            Some(WeatherParticles::EndUpdate) => {
                self.weather_pending = self.weather_count(p);
                if let Ok(mut pair) = LATEST.lock() {
                    *pair = self.weather_pending.clone();
                }
            }
            Some(WeatherParticles::Sort) => {
                if let Some(pair) = self.weather_pending.take() {
                    pair.copy(list, None);
                }
            }
            Some(WeatherParticles::Update) => {
                self.weather_pending = None;
            }
            _ => {}
        }
    }

    pub(super) fn weather_draw_count(&self, list: &HostList, arguments: u64, args: &Arc<Shadow>) {
        if weather_particles(self.pipeline as This) != Some(WeatherParticles::Draw) {
            return;
        }
        let latest = LATEST.lock().ok().and_then(|pair| pair.clone());
        if let Some(pair) = latest.filter(|pair| pair.args == arguments) {
            pair.copy(list, Some(args));
        }
    }

    /// Resolve a promoted root SRV (`promoted_srvs`, e.g. the 4-byte live
    /// particle count read by `Sort`, `EndUpdate`, and `Update`) against the
    /// innermost live shadow copy rather than a fed-heap or enclosing buffer.
    pub(super) fn weather_srv_gpu(
        &mut self,
        list: &HostList,
        view: &View,
        need: u64,
    ) -> Lookup<(u64, u32)> {
        let Some((addr, len, typed)) = crate::descriptor::host::weather_buffer(view, false) else {
            return Ok(None);
        };
        if !typed && !crate::regions::in_taken(addr as usize, len as usize) {
            return Ok(None);
        }
        let Some(live) = shadow::try_find(addr, len.min(16))? else { return Ok(None) };
        let avail = len.min(live.left(addr));
        if avail == 0 {
            return Ok(None);
        }
        if live.only_held() {
            live.owned_use(list, addr, avail, Ask::sized(Who::TableSrv, avail));
        } else {
            live.refresh(list, addr, avail, Ask::sized(Who::TableSrv, avail));
        }
        let offset = live.offset(addr);
        let gpu = live.gpu(addr);
        let bias = (offset & 15) as u32;
        if avail >= need && offset >= u64::from(bias) && gpu >= u64::from(bias) {
            return Ok(Some((gpu - u64::from(bias), bias)));
        }
        let copy_len = avail.min(need);
        let Some(va) = list.card_srv_padded(&live, addr, copy_len, need).filter(|&va| va != 0) else {
            return Ok(None);
        };
        Ok(Some((va, 0)))
    }

    /// Bind the innermost live shadow for the actual read/write range. The
    /// staged descriptor may refer to an enclosing buffer that never saw the
    /// UAV writes. Keep the original descriptor for unrelated shaders and views.
    pub(super) fn weather_slot(
        &mut self,
        list: &HostList,
        host: &crate::descriptor::host::HostHeap,
        heap_key: usize,
        kind: ResourceType,
        view: &View,
    ) -> Lookup<u32> {
        let uav = kind == ResourceType::Uav;
        if !uav && kind != ResourceType::Srv {
            return Ok(None);
        }
        let Some((addr, len, typed)) = crate::descriptor::host::weather_buffer(view, uav) else {
            return Ok(None);
        };
        if (uav || !typed) && !crate::regions::in_taken(addr as usize, len as usize) {
            return Ok(None);
        }
        let Some(live) = shadow::try_find(addr, len.min(16))? else { return Ok(None) };
        if uav
            && (live.host_shape().1.0
                & windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS.0)
                == 0
        {
            return Ok(None);
        }
        let offset = live.offset(addr);
        let bias = offset & 15;
        let avail = len.min(live.left(addr));
        if avail == 0 || !bias.is_multiple_of(4) || (uav && bias != 0) {
            return Ok(None);
        }
        let slot = self.single(heap_key, host).ok_or(UploadUnavailable)?;
        let who = if uav { Who::TableUav } else { Who::TableSrv };
        if live.only_held() {
            live.owned_use(list, addr, avail, Ask::sized(who, avail));
        } else {
            live.refresh(list, addr, avail, Ask::sized(who, avail));
        }
        if uav {
            live.gpu_writes(list, addr, avail);
            host.raw_uav_at(slot, &live.buffer, offset, avail);
        } else {
            host.raw_at(slot, &live.buffer, offset - bias, avail + bias);
            host.set_shift(slot, bias as u32);
        }
        Ok(Some(slot))
    }
}
