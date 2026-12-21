//! GPU load, power and per-process GPU time.
//!
//! The number every other meter shows — `Device Utilization %`, Activity
//! Monitor's GPU History — is the share of time the GPU was busy *at whatever
//! clock it happened to be running*. A GPU parked in its lowest performance
//! state reads 90% busy while drawing half a watt, and one flat out at the top
//! state reads much the same. So the headline here is **load**: the time spent
//! in each performance state weighted by that state's clock, as a share of the
//! top clock. 90% busy at 338 MHz on a 1578 MHz part is 19%.
//!
//! Three sources, none of which needs root:
//!
//! - **IOReport** (`libIOReport`, the private library `powermetrics` sits on):
//!   the `GPUPH` channel is residency per performance state, `GPU Energy` is
//!   cumulative joules. Both are counters, differenced between ticks.
//! - **The device tree's `pmgr` node**: `voltage-states9` is the table of
//!   (frequency, voltage) pairs those states map to.
//! - **The accelerator's user clients** in the IO registry: one child per
//!   process holding a GPU context, each with its pid and the GPU time it has
//!   accumulated. Differenced like the CPU's task times, and unlike those it
//!   covers every user's processes, so `WindowServer` shows up.
//!
//! All of this is undocumented, so every piece degrades on its own: without
//! the residency channel or a matching frequency table, load falls back to
//! plain `Device Utilization %`; without the energy channel there are no
//! watts; without the client entries the process list is empty.

use std::collections::HashMap;
use std::ffi::{CString, c_char, c_void};
use std::ptr::{self, NonNull};
use std::time::Instant;

use objc2_core_foundation::{
    CFArray, CFData, CFDictionary, CFMutableDictionary, CFNumber, CFNumberType, CFRetained,
    CFString, CFType,
};
use objc2_io_kit::{
    IOIteratorNext, IOObjectRelease, IORegistryEntryCreateCFProperty,
    IORegistryEntryGetChildIterator, IOServiceGetMatchingServices, IOServiceMatching,
    kIOMainPortDefault,
};

/// The accelerator's load over the last interval. Ratios are `0.0..=1.0`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Gpu {
    /// Clock-weighted utilization: the headline. Equal to `busy` when the
    /// machine will not say what clock the GPU ran at.
    pub load: f64,
    /// Share of the interval the GPU was doing any work at all, at any clock.
    pub busy: f64,
    /// The average clock while busy, as a share of the top state's.
    pub clock: Option<f64>,
    /// That same average clock in MHz. `None` while idle, too.
    pub mhz: Option<f64>,
    pub watts: Option<f64>,
}

/// One process's GPU use over the last interval.
#[derive(Clone, Copy, Debug)]
pub struct Client {
    pub pid: i32,
    /// Its share of GPU time, scaled by the interval's clock so the rows add
    /// up to [`Gpu::load`]. The driver does not say which process ran at which
    /// clock, so every process gets the interval's average.
    pub share: f64,
}

/// Processes below this share are noise, not rows.
const LEAST_SHARE: f64 = 0.0005;

pub struct Reading {
    pub gpu: Option<Gpu>,
    /// Busiest first, at most [`crate::procs::TOP`].
    pub clients: Vec<Client>,
}

// ---- IOReport --------------------------------------------------------------

#[link(name = "IOReport", kind = "dylib")]
unsafe extern "C" {
    fn IOReportCopyChannelsInGroup(
        group: *const CFString,
        subgroup: *const CFString,
        a: u64,
        b: u64,
        c: u64,
    ) -> *mut CFDictionary;
    fn IOReportMergeChannels(
        into: *const CFDictionary,
        from: *const CFDictionary,
        a: *const c_void,
    );
    fn IOReportCreateSubscription(
        a: *const c_void,
        desired: *const CFDictionary,
        subscribed: *mut *mut CFDictionary,
        channel_id: u64,
        b: *const c_void,
    ) -> *mut CFType;
    fn IOReportCreateSamples(
        subscription: *const CFType,
        subscribed: *const CFDictionary,
        a: *const c_void,
    ) -> *mut CFDictionary;
    fn IOReportCreateSamplesDelta(
        before: *const CFDictionary,
        after: *const CFDictionary,
        a: *const c_void,
    ) -> *mut CFDictionary;
    fn IOReportChannelGetChannelName(channel: *const CFDictionary) -> *const CFString;
    fn IOReportChannelGetUnitLabel(channel: *const CFDictionary) -> *const CFString;
    fn IOReportSimpleGetIntegerValue(channel: *const CFDictionary, index: i32) -> i64;
    fn IOReportStateGetCount(channel: *const CFDictionary) -> i32;
    fn IOReportStateGetNameForIndex(channel: *const CFDictionary, index: i32) -> *const CFString;
    fn IOReportStateGetResidency(channel: *const CFDictionary, index: i32) -> i64;
}

const RESIDENCY_CHANNEL: &str = "GPUPH";
const ENERGY_CHANNEL: &str = "GPU Energy";

/// A subscription to the two channel groups. Both pointers live as long as
/// the widget does, so they are never released.
struct Report {
    subscription: *const CFType,
    channels: *const CFDictionary,
}

impl Report {
    fn open() -> Option<Self> {
        let group = |group: &str, subgroup: Option<&str>| {
            let group = CFString::from_str(group);
            let subgroup = subgroup.map(CFString::from_str);
            // SAFETY: both strings outlive the call; a null subgroup asks for
            // the whole group. The result follows the copy rule.
            let channels = unsafe {
                IOReportCopyChannelsInGroup(
                    &*group,
                    subgroup.as_deref().map_or(ptr::null(), |s| s),
                    0,
                    0,
                    0,
                )
            };
            NonNull::new(channels).map(|c| unsafe { CFRetained::from_raw(c) })
        };

        // Either group may be missing; subscribe to whatever exists.
        let states = group("GPU Stats", Some("GPU Performance States"));
        // The energy group has a channel per power rail; sampling all of
        // them costs several times what the one that matters does.
        let energy = group("Energy Model", None).filter(|all| keep_only(all, ENERGY_CHANNEL));
        let desired = match (states, energy) {
            (Some(states), Some(energy)) => {
                // SAFETY: both are live channel dictionaries.
                unsafe { IOReportMergeChannels(&*states, &*energy, ptr::null()) };
                states
            }
            (Some(only), None) | (None, Some(only)) => only,
            (None, None) => return None,
        };

        let mut channels: *mut CFDictionary = ptr::null_mut();
        // SAFETY: `desired` is live and `channels` is valid for writes.
        let subscription = unsafe {
            IOReportCreateSubscription(ptr::null(), &*desired, &mut channels, 0, ptr::null())
        };
        (!subscription.is_null() && !channels.is_null()).then_some(Report {
            subscription,
            channels,
        })
    }

    fn sample(&self) -> Option<CFRetained<CFDictionary>> {
        // SAFETY: both pointers came from a successful subscription.
        let samples =
            unsafe { IOReportCreateSamples(self.subscription, self.channels, ptr::null()) };
        NonNull::new(samples).map(|s| unsafe { CFRetained::from_raw(s) })
    }
}

/// Cut a channel dictionary down to the channels called `name`; false if
/// there are none.
fn keep_only(channels: &CFDictionary, name: &str) -> bool {
    const LIST: &str = "IOReportChannels";
    let Some(all) = lookup(channels, LIST).and_then(|c| c.downcast::<CFArray>().ok()) else {
        return false;
    };
    // SAFETY: the channel list is an array of CF objects.
    let all = unsafe { all.cast_unchecked::<CFType>() };
    let kept: Vec<CFRetained<CFType>> = (0..all.len())
        .filter_map(|index| all.get(index))
        .filter(|channel| {
            channel
                .downcast_ref::<CFDictionary>()
                .is_some_and(|channel| {
                    // SAFETY: a live channel dictionary; the name is copied out.
                    unsafe { string(IOReportChannelGetChannelName(channel)) == name }
                })
        })
        .collect();
    if kept.is_empty() {
        return false;
    }
    let kept: Vec<&CFType> = kept.iter().map(|channel| &**channel).collect();
    let kept = CFArray::from_objects(&kept);
    let key = CFString::from_str(LIST);
    // SAFETY: IOReportCopyChannelsInGroup hands back a mutable dictionary,
    // which retains the key and the new list.
    unsafe {
        let channels = &*ptr::from_ref(channels).cast::<CFMutableDictionary>();
        CFMutableDictionary::set_value(
            Some(channels),
            ptr::from_ref::<CFString>(&key).cast(),
            ptr::from_ref::<CFArray<CFType>>(&kept).cast(),
        );
    }
    true
}

/// What one interval's delta says: residency per performance state, in the
/// driver's order with its names, and the energy spent.
#[derive(Default)]
struct Interval {
    states: Vec<(String, f64)>,
    joules: Option<f64>,
}

fn interval(before: &CFDictionary, after: &CFDictionary) -> Interval {
    let mut out = Interval::default();
    // SAFETY: both are sample dictionaries from the same subscription.
    let delta = unsafe { IOReportCreateSamplesDelta(before, after, ptr::null()) };
    let Some(delta) = NonNull::new(delta).map(|d| unsafe { CFRetained::from_raw(d) }) else {
        return out;
    };
    let Some(channels) =
        lookup(&delta, "IOReportChannels").and_then(|c| c.downcast::<CFArray>().ok())
    else {
        return out;
    };
    // SAFETY: the channel list is an array of CF objects.
    let channels = unsafe { channels.cast_unchecked::<CFType>() };

    for index in 0..channels.len() {
        let Some(channel) = channels.get(index) else {
            continue;
        };
        let Some(channel) = channel.downcast_ref::<CFDictionary>() else {
            continue;
        };
        let channel: *const CFDictionary = channel;
        // SAFETY: `channel` is a live channel dictionary for every call below;
        // the strings follow the get rule and are copied out at once.
        let name = unsafe { string(IOReportChannelGetChannelName(channel)) };
        match name.as_str() {
            RESIDENCY_CHANNEL => {
                let count = unsafe { IOReportStateGetCount(channel) };
                out.states = (0..count.max(0))
                    .map(|state| unsafe {
                        (
                            string(IOReportStateGetNameForIndex(channel, state)),
                            IOReportStateGetResidency(channel, state).max(0) as f64,
                        )
                    })
                    .collect();
            }
            ENERGY_CHANNEL => {
                let scale = match unsafe { string(IOReportChannelGetUnitLabel(channel)) }.as_str() {
                    "mJ" => 1e-3,
                    "uJ" | "µJ" => 1e-6,
                    "nJ" => 1e-9,
                    _ => continue,
                };
                let value = unsafe { IOReportSimpleGetIntegerValue(channel, 0) };
                out.joules = Some(value.max(0) as f64 * scale);
            }
            _ => {}
        }
    }
    out
}

/// # Safety
/// `text` must be null or a live CFString.
unsafe fn string(text: *const CFString) -> String {
    unsafe { text.as_ref() }.map_or_else(String::new, |s| s.to_string())
}

// ---- the arithmetic ----------------------------------------------------------

/// States the GPU is not clocked in. Everything else is a performance state.
fn is_off(state: &str) -> bool {
    matches!(state, "OFF" | "IDLE" | "DOWN")
}

/// Busy share, and — when `mhz` has exactly one frequency per performance
/// state — the clock-weighted load and the average clock while busy.
fn weigh(states: &[(String, f64)], mhz: &[f64]) -> Option<Gpu> {
    let total: f64 = states.iter().map(|(_, time)| time).sum();
    if total <= 0.0 {
        return None;
    }
    let active: Vec<f64> = states
        .iter()
        .filter(|(name, _)| !is_off(name))
        .map(|(_, time)| *time)
        .collect();
    let active_time: f64 = active.iter().sum();
    let busy = active_time / total;

    let top = mhz.iter().copied().fold(0.0, f64::max);
    if active.len() != mhz.len() || top <= 0.0 {
        return Some(Gpu {
            load: busy,
            busy,
            ..Gpu::default()
        });
    }
    let weighted: f64 = active.iter().zip(mhz).map(|(time, mhz)| time * mhz).sum();
    let average = (active_time > 0.0).then(|| weighted / active_time);
    Some(Gpu {
        load: weighted / (total * top),
        busy,
        clock: Some(average.map_or(0.0, |mhz| mhz / top)),
        mhz: average,
        watts: None,
    })
}

// ---- the IO registry ---------------------------------------------------------

fn each_service(class: &str, mut visit: impl FnMut(u32)) {
    let Ok(class) = CString::new(class) else {
        return;
    };
    let Some(matching) = (unsafe { IOServiceMatching(class.as_ptr()) }) else {
        return;
    };
    // SAFETY: IOServiceMatching returns a dictionary; IOServiceGetMatchingServices
    // consumes the reference it is handed.
    let matching = unsafe { CFRetained::cast_unchecked::<CFDictionary>(matching) };
    let mut iterator = 0;
    // SAFETY: `iterator` is valid for writes and only read back on success.
    if unsafe { IOServiceGetMatchingServices(kIOMainPortDefault, Some(matching), &mut iterator) }
        != 0
    {
        return;
    }
    drain(iterator, &mut visit);
}

/// Visit and release every entry of an iterator, then the iterator itself.
fn drain(iterator: u32, visit: &mut impl FnMut(u32)) {
    loop {
        let entry = IOIteratorNext(iterator);
        if entry == 0 {
            break;
        }
        visit(entry);
        IOObjectRelease(entry);
    }
    IOObjectRelease(iterator);
}

fn property(entry: u32, key: &str) -> Option<CFRetained<CFType>> {
    // SAFETY: `entry` is a live registry entry for the duration of the visit.
    unsafe { IORegistryEntryCreateCFProperty(entry, Some(&CFString::from_str(key)), None, 0) }
}

fn lookup(dictionary: &CFDictionary, key: &str) -> Option<CFRetained<CFType>> {
    // SAFETY: IOKit and IOReport dictionaries are keyed by CFString.
    unsafe { dictionary.cast_unchecked::<CFString, CFType>() }.get(&CFString::from_str(key))
}

fn number(value: &CFType) -> Option<f64> {
    let number = value.downcast_ref::<CFNumber>()?;
    let mut out = 0.0f64;
    // SAFETY: DoubleType matches the f64 we hand it; CFNumber converts to it.
    let ok = unsafe { number.value(CFNumberType::DoubleType, (&raw mut out).cast::<c_void>()) };
    ok.then_some(out)
}

/// The clock of each GPU performance state in MHz, lowest state first, from
/// `voltage-states9` on the power manager's device tree node: little-endian
/// (Hz, mV) pairs. A leading zero-frequency entry stands for "off" on newer
/// chips and is dropped, so what is left lines up with the P-states.
fn frequencies() -> Vec<f64> {
    let mut table = Vec::new();
    each_service("AppleARMIODevice", |entry| {
        if !table.is_empty() {
            return;
        }
        if let Some(data) =
            property(entry, "voltage-states9").and_then(|p| p.downcast::<CFData>().ok())
        {
            table = parse_frequencies(&data.to_vec());
        }
    });
    table
}

fn parse_frequencies(bytes: &[u8]) -> Vec<f64> {
    bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|pair| u32::from_le_bytes([pair[0], pair[1], pair[2], pair[3]]))
        .filter(|hz| *hz > 0)
        .map(|hz| f64::from(hz) / 1e6)
        .collect()
}

/// `Device Utilization %` of the busiest accelerator: the fallback when the
/// residency channel is missing, and the same number Activity Monitor plots.
fn device_utilization() -> Option<f64> {
    let mut busiest: Option<f64> = None;
    each_service("IOAccelerator", |entry| {
        let utilization = property(entry, "PerformanceStatistics")
            .and_then(|p| p.downcast::<CFDictionary>().ok())
            .and_then(|stats| lookup(&stats, "Device Utilization %"))
            .and_then(|value| number(&value));
        if let Some(percent) = utilization {
            let ratio = (percent / 100.0).clamp(0.0, 1.0);
            busiest = Some(busiest.map_or(ratio, |best| best.max(ratio)));
        }
    });
    busiest
}

/// Cumulative GPU time per process, in nanoseconds. Each process holding a
/// GPU context has one or more user-client children under the accelerator;
/// `IOUserClientCreator` is "pid N, name" and `AppUsage` lists the time each
/// of its command queues has accumulated.
fn client_times() -> HashMap<i32, u64> {
    let mut times: HashMap<i32, u64> = HashMap::new();
    each_service("IOAccelerator", |accelerator| {
        let mut plane = [0 as c_char; 128];
        for (slot, byte) in plane.iter_mut().zip(b"IOService") {
            *slot = *byte as c_char;
        }
        let mut children = 0;
        // SAFETY: `plane` is a NUL-terminated io_name_t and `children` is
        // valid for writes.
        if unsafe { IORegistryEntryGetChildIterator(accelerator, &mut plane, &mut children) } != 0 {
            return;
        }
        drain(children, &mut |client| {
            let Some(pid) = property(client, "IOUserClientCreator")
                .and_then(|p| p.downcast::<CFString>().ok())
                .and_then(|creator| creator_pid(&creator.to_string()))
            else {
                return;
            };
            let total = times.entry(pid).or_insert(0);
            let Some(usage) =
                property(client, "AppUsage").and_then(|p| p.downcast::<CFArray>().ok())
            else {
                return;
            };
            // SAFETY: registry arrays hold CF objects.
            let usage = unsafe { usage.cast_unchecked::<CFType>() };
            for index in 0..usage.len() {
                let time = usage
                    .get(index)
                    .and_then(|queue| queue.downcast::<CFDictionary>().ok())
                    .and_then(|queue| lookup(&queue, "accumulatedGPUTime"))
                    .and_then(|value| number(&value));
                if let Some(time) = time {
                    *total = total.saturating_add(time.max(0.0) as u64);
                }
            }
        });
    });
    times
}

/// The pid out of "pid 170, WindowServer".
fn creator_pid(creator: &str) -> Option<i32> {
    creator
        .strip_prefix("pid ")?
        .split(',')
        .next()?
        .trim()
        .parse()
        .ok()
}

// ---- the sampler -------------------------------------------------------------

/// Holds the previous counters so successive samples can be differenced, like
/// [`crate::cpu::Sampler`] does for the cores.
pub struct Sampler {
    report: Option<Report>,
    /// MHz per performance state; empty when the machine will not say.
    mhz: Vec<f64>,
    previous: Option<Previous>,
}

struct Previous {
    taken: Instant,
    samples: Option<CFRetained<CFDictionary>>,
    clients: HashMap<i32, u64>,
}

impl Default for Sampler {
    fn default() -> Self {
        Sampler {
            report: Report::open(),
            mhz: frequencies(),
            previous: None,
        }
    }
}

impl Sampler {
    /// The GPU's load and its busiest processes since the previous call. The
    /// first call only primes the baseline: every figure here is a rate.
    pub fn sample(&mut self) -> Reading {
        let now = Previous {
            taken: Instant::now(),
            samples: self.report.as_ref().and_then(Report::sample),
            clients: client_times(),
        };
        let Some(before) = self.previous.replace(now) else {
            return Reading {
                gpu: None,
                clients: Vec::new(),
            };
        };
        let now = self.previous.as_ref().expect("just stored");
        let seconds = now.taken.duration_since(before.taken).as_secs_f64();
        if seconds <= 0.0 {
            return Reading {
                gpu: None,
                clients: Vec::new(),
            };
        }

        let interval = match (&before.samples, &now.samples) {
            (Some(before), Some(after)) => interval(before, after),
            _ => Interval::default(),
        };
        let gpu = weigh(&interval.states, &self.mhz)
            .or_else(|| {
                device_utilization().map(|busy| Gpu {
                    load: busy,
                    busy,
                    ..Gpu::default()
                })
            })
            .map(|gpu| Gpu {
                watts: interval.joules.map(|joules| joules / seconds),
                ..gpu
            });

        // Weighted by the same clock as the headline, so the rows add up to it.
        let clock = gpu.and_then(|gpu| gpu.clock).unwrap_or(1.0);
        let mut clients: Vec<Client> = now
            .clients
            .iter()
            .filter_map(|(&pid, &total)| {
                // A process that closed a context goes backwards, and one that
                // just appeared has no baseline: neither has a delta.
                let delta = total.checked_sub(*before.clients.get(&pid)?)?;
                let share = delta as f64 / 1e9 / seconds * clock;
                (share >= LEAST_SHARE).then_some(Client { pid, share })
            })
            .collect();
        clients.sort_by(|a, b| b.share.total_cmp(&a.share));
        clients.truncate(crate::procs::TOP);

        Reading { gpu, clients }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn states(times: &[(&str, f64)]) -> Vec<(String, f64)> {
        times.iter().map(|(n, t)| (n.to_string(), *t)).collect()
    }

    /// Busy at the bottom clock is a small load; busy at the top is a full one.
    #[test]
    fn weighs_busy_time_by_clock() {
        let mhz = [338.0, 1578.0];
        let low = weigh(&states(&[("OFF", 10.0), ("P1", 90.0), ("P2", 0.0)]), &mhz).unwrap();
        assert!((low.busy - 0.9).abs() < 1e-9);
        assert!((low.load - 0.9 * 338.0 / 1578.0).abs() < 1e-9);
        assert_eq!(low.mhz, Some(338.0));

        let high = weigh(&states(&[("OFF", 1.0), ("P1", 0.0), ("P2", 99.0)]), &mhz).unwrap();
        assert!((high.load - 0.99).abs() < 1e-9);
        assert_eq!(high.clock, Some(1.0));
    }

    #[test]
    fn idle_has_no_clock_and_no_load() {
        let idle = weigh(&states(&[("OFF", 100.0), ("P1", 0.0)]), &[338.0]).unwrap();
        assert_eq!((idle.load, idle.busy, idle.mhz), (0.0, 0.0, None));
        assert!(weigh(&states(&[("OFF", 0.0), ("P1", 0.0)]), &[338.0]).is_none());
    }

    /// A table that does not line up with the states must not be applied.
    #[test]
    fn mismatched_table_falls_back_to_busy() {
        let gpu = weigh(&states(&[("OFF", 50.0), ("P1", 50.0)]), &[338.0, 618.0]).unwrap();
        assert_eq!((gpu.load, gpu.busy, gpu.clock), (0.5, 0.5, None));
    }

    #[test]
    fn parses_the_frequency_table() {
        let mut bytes = Vec::new();
        for (hz, mv) in [(0u32, 125u32), (338_000_000, 595), (618_000_000, 635)] {
            bytes.extend(hz.to_le_bytes());
            bytes.extend(mv.to_le_bytes());
        }
        assert_eq!(parse_frequencies(&bytes), vec![338.0, 618.0]);
        assert_eq!(creator_pid("pid 170, WindowServer"), Some(170));
        assert_eq!(creator_pid("WindowServer"), None);
    }

    /// Against the real machine: prints what it reads, and checks the parts
    /// hang together wherever the machine reports them.
    #[test]
    fn samples_this_machine() {
        let mut sampler = Sampler::default();
        eprintln!("report={} mhz={:?}", sampler.report.is_some(), sampler.mhz);
        assert!(sampler.sample().gpu.is_none(), "first sample only primes");
        std::thread::sleep(Duration::from_millis(1000));
        let started = Instant::now();
        let reading = sampler.sample();
        eprintln!("sample took {:?}", started.elapsed());
        let started = Instant::now();
        let clients = client_times();
        eprintln!(
            "  of which {} clients took {:?}",
            clients.len(),
            started.elapsed()
        );
        eprintln!("gpu={:?}", reading.gpu);
        eprintln!("device utilization={:?}", device_utilization());
        for client in &reading.clients {
            eprintln!("  pid {} {:.2}%", client.pid, client.share * 100.0);
        }
        if let Some(gpu) = reading.gpu {
            assert!((0.0..=1.0).contains(&gpu.busy), "busy {}", gpu.busy);
            assert!(gpu.load <= gpu.busy + 1e-9, "load above busy");
            let listed: f64 = reading.clients.iter().map(|c| c.share).sum();
            assert!(
                listed <= gpu.load + 0.05,
                "rows {listed} exceed load {}",
                gpu.load
            );
        }
    }
}
