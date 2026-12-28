//! macOS collector: Mach for CPU and memory, sysctl for the process table and
//! network, libproc for per-process use, IOKit for disks.

// libc points to the mach2 crate for a handful of Mach calls. Not worth a
// dependency.
#![allow(deprecated)]

use super::users::Users;
use super::{load_average, Source};
use crate::model::{CoreTicks, Device, Memory, RawProc, RawSample};
use std::collections::HashMap;
use std::ffi::{c_int, c_void, CStr};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use std::{io, mem, ptr, slice};

pub struct MacOs {
    host: libc::mach_port_t,
    /// Who we are. Only root may look into other people's processes.
    euid: u32,
    page_size: u64,
    mem_total: u64,
    /// Mach time to nanoseconds: 1/1 on Intel, 125/3 on Apple silicon.
    timebase: (u64, u64),
    users: Users,
    names: Names,
    disks: disk::Disks,
    /// Reused for the process table and interface list.
    buf: Vec<u8>,
}

impl MacOs {
    pub fn new() -> io::Result<Self> {
        let mut tb = libc::mach_timebase_info { numer: 0, denom: 0 };
        // SAFETY: `tb` is live, and mach_host_self has no preconditions. It is
        // called once because every call takes another reference to the port.
        let host = unsafe {
            libc::mach_timebase_info(&mut tb);
            libc::mach_host_self()
        };
        if tb.denom == 0 {
            return Err(io::Error::other("no Mach timebase"));
        }
        Ok(Self {
            host,
            // SAFETY: geteuid cannot fail and has no preconditions.
            euid: unsafe { libc::geteuid() },
            // SAFETY: sysconf takes a plain integer.
            page_size: unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64,
            mem_total: sysctl_value(c"hw.memsize")?,
            timebase: (tb.numer.into(), tb.denom.into()),
            users: Users::default(),
            names: Names::default(),
            disks: disk::Disks::new(),
            buf: Vec::new(),
        })
    }

    fn cores(&self) -> io::Result<Vec<CoreTicks>> {
        let mut count = 0;
        let mut info: libc::processor_info_array_t = ptr::null_mut();
        let mut len = 0;
        // SAFETY: all out-pointers are live. On success the kernel maps `len`
        // integers at `info`, four for each of `count` cores. They are copied
        // out and the mapping is released exactly once.
        unsafe {
            check(libc::host_processor_info(
                self.host,
                libc::PROCESSOR_CPU_LOAD_INFO,
                &mut count,
                &mut info,
                &mut len,
            ))?;
            let ticks = slice::from_raw_parts(info.cast::<u32>(), len as usize);
            let cores = ticks
                .as_chunks::<{ libc::CPU_STATE_MAX as usize }>()
                .0
                .iter()
                .zip(0..)
                .map(|(t, id)| {
                    let total = t.iter().map(|&n| u64::from(n)).sum();
                    let idle = u64::from(t[libc::CPU_STATE_IDLE as usize]);
                    CoreTicks {
                        id,
                        busy: total - idle,
                        total,
                    }
                })
                .collect();
            libc::vm_deallocate(
                libc::mach_task_self(),
                info as libc::vm_address_t,
                len as usize * mem::size_of::<c_int>(),
            );
            Ok(cores)
        }
    }

    /// "Used" as Activity Monitor counts it: app memory, wired and compressed.
    /// Cached files are left out because they are given up on demand.
    fn memory(&self) -> io::Result<Memory> {
        let mut count = libc::HOST_VM_INFO64_COUNT;
        // SAFETY: vm_statistics64 is plain integers, so zero is valid, and
        // `count` states its size to the kernel.
        let vm = unsafe {
            let mut vm: libc::vm_statistics64 = mem::zeroed();
            check(libc::host_statistics64(
                self.host,
                libc::HOST_VM_INFO64,
                ptr::from_mut(&mut vm).cast(),
                &mut count,
            ))?;
            vm
        };
        let app = u64::from(vm.internal_page_count).saturating_sub(vm.purgeable_count.into());
        let pages = app + u64::from(vm.wire_count) + u64::from(vm.compressor_page_count);
        let swap: libc::xsw_usage = sysctl_value(c"vm.swapusage")?;
        Ok(Memory {
            total: self.mem_total,
            used: (pages * self.page_size).min(self.mem_total),
            swap_total: swap.xsu_total,
            swap_used: swap.xsu_used,
        })
    }

    fn network(&mut self) -> io::Result<Vec<Device>> {
        const NETLINK_GENERIC: c_int = 0;
        const IFMIB_IFALLDATA: c_int = 3;
        const IFDATA_GENERAL: c_int = 1;
        let mib = [
            libc::CTL_NET,
            libc::PF_LINK,
            NETLINK_GENERIC,
            IFMIB_IFALLDATA,
            0,
            IFDATA_GENERAL,
        ];
        sysctl_bytes(&mib, &mut self.buf)?;
        Ok(interfaces(&self.buf))
    }

    fn processes(&mut self) -> io::Result<Vec<RawProc>> {
        let mib = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_ALL, 0];
        sysctl_bytes(&mib, &mut self.buf)?;
        let mut procs = Vec::with_capacity(self.buf.len() / kinfo::SIZE);
        for entry in self.buf.as_chunks().0.iter().map(kinfo::parse) {
            // Asking anyway would be refused, but only after a system call.
            let readable = self.euid == 0 || self.euid == entry.uid;
            let usage = readable.then(|| usage(entry.pid)).flatten();
            let (numer, denom) = self.timebase;
            procs.push(RawProc {
                pid: entry.pid,
                start: entry.start,
                user: self.users.name(entry.uid),
                name: self.names.get(&entry),
                cpu_ns: usage.map(|u| {
                    let ticks = u128::from(u.ri_user_time + u.ri_system_time);
                    (ticks * u128::from(numer) / u128::from(denom)) as u64
                }),
                mem: usage.map(|u| u.ri_phys_footprint),
            });
        }
        self.names.forget_unused();
        Ok(procs)
    }
}

impl Source for MacOs {
    fn sample(&mut self) -> io::Result<RawSample> {
        let at = Instant::now();
        Ok(RawSample {
            at,
            cores: self.cores()?,
            mem: self.memory()?,
            net: self.network()?,
            disk: self.disks.read(),
            load: load_average(),
            uptime: uptime()?,
            procs: self.processes()?,
        })
    }
}

/// Start time of `pid`, in the same unit as [`RawProc::start`].
pub fn start_time(pid: i32) -> Option<u64> {
    let mib = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_PID, pid];
    let mut buf = Vec::new();
    sysctl_bytes(&mib, &mut buf).ok()?;
    let entry = kinfo::parse(buf.first_chunk()?);
    (entry.pid == pid).then_some(entry.start)
}

fn uptime() -> io::Result<Duration> {
    let boot: libc::timeval = sysctl_value(c"kern.boottime")?;
    let boot = UNIX_EPOCH + Duration::from_secs(boot.tv_sec.max(0) as u64);
    Ok(SystemTime::now().duration_since(boot).unwrap_or_default())
}

/// CPU time and memory of one process. `None` when it belongs to someone else
/// and we are not root, or when it has just exited.
fn usage(pid: i32) -> Option<libc::rusage_info_v0> {
    // SAFETY: the struct is plain integers, and flavor V0 writes exactly one.
    unsafe {
        let mut info: libc::rusage_info_v0 = mem::zeroed();
        let rc = libc::proc_pid_rusage(
            pid,
            libc::RUSAGE_INFO_V0,
            ptr::from_mut(&mut info).cast::<libc::rusage_info_t>(),
        );
        (rc == 0).then_some(info)
    }
}

/// Full process names. The process table cuts them at 16 bytes, so the name is
/// taken from the executable's path, which costs a system call and is cached.
#[derive(Default)]
struct Names {
    known: HashMap<(i32, u64), Name>,
    round: u64,
}

struct Name {
    /// The short name it was looked up for. `exec` changes it, keeping the PID.
    short: [u8; kinfo::COMM_LEN],
    full: Arc<str>,
    seen: u64,
}

impl Names {
    fn get(&mut self, entry: &kinfo::Entry) -> Arc<str> {
        let round = self.round;
        let name = self
            .known
            .entry((entry.pid, entry.start))
            .and_modify(|n| {
                n.seen = round;
                if n.short != entry.comm {
                    n.short = entry.comm;
                    n.full = full_name(entry);
                }
            })
            .or_insert_with(|| Name {
                short: entry.comm,
                full: full_name(entry),
                seen: round,
            });
        name.full.clone()
    }

    fn forget_unused(&mut self) {
        let round = self.round;
        self.known.retain(|_, n| n.seen == round);
        self.round += 1;
    }
}

fn full_name(entry: &kinfo::Entry) -> Arc<str> {
    let mut buf = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the buffer is live and its real length is passed.
    let len = unsafe { libc::proc_pidpath(entry.pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    let path = &buf[..len.max(0) as usize];
    let file = path.rsplit(|&b| b == b'/').next().unwrap_or_default();
    let name = if file.is_empty() {
        until_nul(&entry.comm)
    } else {
        file
    };
    String::from_utf8_lossy(name).into()
}

fn until_nul(bytes: &[u8]) -> &[u8] {
    bytes.split(|&b| b == 0).next().unwrap_or_default()
}

/// Fields of `struct kinfo_proc`, which the libc crate does not declare. The
/// layout is public ABI and the same on Intel and Apple silicon. Offsets come
/// from `offsetof` against the SDK header.
mod kinfo {
    pub const SIZE: usize = 648;
    pub const COMM_LEN: usize = 16;

    pub struct Entry {
        pub pid: i32,
        pub uid: u32,
        /// Microseconds since 1970.
        pub start: u64,
        pub comm: [u8; COMM_LEN],
    }

    pub fn parse(raw: &[u8; SIZE]) -> Entry {
        let word = |at: usize| u32::from_ne_bytes(raw[at..at + 4].try_into().unwrap());
        let secs = u64::from_ne_bytes(raw[0..8].try_into().unwrap());
        Entry {
            start: secs.wrapping_mul(1_000_000) + u64::from(word(8)),
            pid: word(40) as i32,
            uid: word(420),
            comm: raw[243..243 + COMM_LEN].try_into().unwrap(),
        }
    }
}

/// Hardware interfaces in an `IFMIB_IFALLDATA` reply, an array of `struct
/// ifmibdata`. Loopback, tunnels and bridges are left out: their traffic also
/// passes through a real interface.
///
/// The better-known `NET_RT_IFLIST2` is not used because macOS cuts its byte
/// counters to 32 bits for ordinary programs, so they wrap every 4 GiB.
fn interfaces(reply: &[u8]) -> Vec<Device> {
    const SIZE: usize = 180;
    const NAME_LEN: usize = 16;
    const TYPE: usize = 52;
    const RECEIVED: usize = TYPE + 64;
    const SENT: usize = TYPE + 72;
    const ETHERNET: u8 = 0x06;
    const CELLULAR: u8 = 0xff;
    reply
        .as_chunks::<SIZE>()
        .0
        .iter()
        .filter_map(|entry| {
            let number = |at: usize| u64::from_ne_bytes(entry[at..at + 8].try_into().unwrap());
            let name = until_nul(&entry[..NAME_LEN]);
            // vmenet is the host end of a virtual machine's network.
            let wanted = matches!(entry[TYPE], ETHERNET | CELLULAR) && !name.starts_with(b"vmenet");
            wanted.then(|| Device {
                name: String::from_utf8_lossy(name).into_owned(),
                read: number(RECEIVED),
                written: number(SENT),
            })
        })
        .collect()
}

mod disk {
    //! Byte counters of every physical disk, from the IOKit registry.

    use crate::model::Device;
    use std::ffi::{c_char, c_int, c_void, CStr};
    use std::ptr;

    type CfType = *const c_void;
    type IoObject = u32;

    const UTF8: u32 = 0x0800_0100;
    const SINT64: isize = 4;
    const SEARCH_PARENTS: u32 = 1 | 2;

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFStringCreateWithCString(alloc: CfType, text: *const c_char, encoding: u32) -> CfType;
        fn CFDictionaryGetValue(dict: CfType, key: CfType) -> CfType;
        fn CFNumberGetValue(number: CfType, kind: isize, out: *mut c_void) -> u8;
        fn CFEqual(a: CfType, b: CfType) -> u8;
        fn CFRelease(object: CfType);
    }

    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        fn IOServiceMatching(name: *const c_char) -> CfType;
        fn IOServiceGetMatchingServices(port: u32, matching: CfType, out: *mut IoObject) -> c_int;
        fn IOIteratorNext(iterator: IoObject) -> IoObject;
        fn IOObjectRelease(object: IoObject) -> c_int;
        fn IORegistryEntryGetRegistryEntryID(entry: IoObject, id: *mut u64) -> c_int;
        fn IORegistryEntryCreateCFProperty(
            entry: IoObject,
            key: CfType,
            alloc: CfType,
            options: u32,
        ) -> CfType;
        fn IORegistryEntrySearchCFProperty(
            entry: IoObject,
            plane: *const c_char,
            key: CfType,
            alloc: CfType,
            options: u32,
        ) -> CfType;
    }

    /// An owned CoreFoundation object, released on drop. Never null.
    struct Cf(CfType);

    impl Cf {
        fn new(object: CfType) -> Option<Self> {
            (!object.is_null()).then_some(Self(object))
        }

        fn string(text: &CStr) -> Self {
            // SAFETY: `text` is NUL-terminated and copied by the call.
            let object = unsafe { CFStringCreateWithCString(ptr::null(), text.as_ptr(), UTF8) };
            Self::new(object).expect("out of memory")
        }
    }

    impl Drop for Cf {
        fn drop(&mut self) {
            // SAFETY: we own one reference, and give it up only here.
            unsafe { CFRelease(self.0) }
        }
    }

    pub struct Disks {
        statistics: Cf,
        bytes_read: Cf,
        bytes_written: Cf,
        protocol: Cf,
        interconnect: Cf,
        virtual_interface: Cf,
    }

    // SAFETY: the strings are immutable, and CoreFoundation reference counts
    // are atomic, so using and dropping them on another thread is sound.
    unsafe impl Send for Disks {}

    impl Disks {
        pub fn new() -> Self {
            Self {
                statistics: Cf::string(c"Statistics"),
                bytes_read: Cf::string(c"Bytes (Read)"),
                bytes_written: Cf::string(c"Bytes (Write)"),
                protocol: Cf::string(c"Protocol Characteristics"),
                interconnect: Cf::string(c"Physical Interconnect"),
                virtual_interface: Cf::string(c"Virtual Interface"),
            }
        }

        pub fn read(&self) -> Vec<Device> {
            let mut disks = Vec::new();
            let mut iterator = 0;
            // SAFETY: IOServiceGetMatchingServices consumes the dictionary. The
            // iterator and every entry it yields are released exactly once.
            unsafe {
                let matching = IOServiceMatching(c"IOBlockStorageDriver".as_ptr());
                if IOServiceGetMatchingServices(0, matching, &mut iterator) != 0 {
                    return disks;
                }
                loop {
                    let entry = IOIteratorNext(iterator);
                    if entry == 0 {
                        break;
                    }
                    if !self.is_disk_image(entry) {
                        disks.extend(self.counters(entry));
                    }
                    IOObjectRelease(entry);
                }
                IOObjectRelease(iterator);
            }
            disks
        }

        /// # Safety
        /// `entry` must be a live registry entry.
        unsafe fn counters(&self, entry: IoObject) -> Option<Device> {
            let mut id = 0;
            IORegistryEntryGetRegistryEntryID(entry, &mut id);
            let stats = Cf::new(IORegistryEntryCreateCFProperty(
                entry,
                self.statistics.0,
                ptr::null(),
                0,
            ))?;
            let number = |key: &Cf| {
                let value = CFDictionaryGetValue(stats.0, key.0);
                let mut n = 0i64;
                let ok = !value.is_null()
                    && CFNumberGetValue(value, SINT64, ptr::from_mut(&mut n).cast()) != 0;
                ok.then_some(n.max(0) as u64)
            };
            Some(Device {
                name: id.to_string(),
                read: number(&self.bytes_read)?,
                written: number(&self.bytes_written)?,
            })
        }

        /// A mounted disk image repeats the traffic of the disk it is stored on.
        ///
        /// # Safety
        /// `entry` must be a live registry entry.
        unsafe fn is_disk_image(&self, entry: IoObject) -> bool {
            let found = Cf::new(IORegistryEntrySearchCFProperty(
                entry,
                c"IOService".as_ptr(),
                self.protocol.0,
                ptr::null(),
                SEARCH_PARENTS,
            ));
            found.is_some_and(|protocol| {
                let kind = CFDictionaryGetValue(protocol.0, self.interconnect.0);
                !kind.is_null() && CFEqual(kind, self.virtual_interface.0) != 0
            })
        }
    }
}

fn check(kern_return: c_int) -> io::Result<()> {
    if kern_return == 0 {
        Ok(())
    } else {
        Err(io::Error::other(format!("Mach error {kern_return}")))
    }
}

/// Reads a fixed-size sysctl value. `T` must be plain integers.
fn sysctl_value<T: Copy>(name: &CStr) -> io::Result<T> {
    let mut len = mem::size_of::<T>();
    let mut value = mem::MaybeUninit::<T>::zeroed();
    // SAFETY: `len` is the size of `value`, so the kernel cannot overrun it,
    // and the length check below rejects a partial write.
    unsafe {
        let out = value.as_mut_ptr().cast::<c_void>();
        if libc::sysctlbyname(name.as_ptr(), out, &mut len, ptr::null_mut(), 0) != 0 {
            return Err(io::Error::last_os_error());
        }
        if len != mem::size_of::<T>() {
            return Err(io::Error::other(format!("unexpected size of {name:?}")));
        }
        Ok(value.assume_init())
    }
}

/// Reads a variable-size sysctl into `buf`, leaving exactly the reply in it.
fn sysctl_bytes(mib: &[c_int], buf: &mut Vec<u8>) -> io::Result<()> {
    // The table can grow between asking for its size and reading it, so leave
    // some slack and try again if that was not enough.
    for _ in 0..5 {
        let mut len = 0;
        sysctl(mib, ptr::null_mut(), &mut len)?;
        len += len / 8 + 1024;
        buf.resize(len, 0);
        match sysctl(mib, buf.as_mut_ptr(), &mut len) {
            Ok(()) => {
                buf.truncate(len);
                return Ok(());
            }
            Err(e) if e.raw_os_error() == Some(libc::ENOMEM) => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("process table keeps growing"))
}

fn sysctl(mib: &[c_int], out: *mut u8, len: &mut usize) -> io::Result<()> {
    // SAFETY: private helper. `out` is null (asking for the size) or points to
    // `len` writable bytes, and the kernel does not write through `mib`.
    let rc = unsafe {
        libc::sysctl(
            mib.as_ptr().cast_mut(),
            mib.len() as u32,
            out.cast(),
            len,
            ptr::null_mut(),
            0,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interfaces_keep_64_bits_and_drop_what_is_not_hardware() {
        let entry = |name: &str, kind: u8, received: u64| {
            let mut raw = [0u8; 180];
            raw[..name.len()].copy_from_slice(name.as_bytes());
            raw[52] = kind;
            raw[116..124].copy_from_slice(&received.to_ne_bytes());
            raw[124..132].copy_from_slice(&7u64.to_ne_bytes());
            raw
        };
        let mut reply = Vec::new();
        reply.extend(entry("lo0", 0x18, 1));
        reply.extend(entry("en0", 0x06, 25_555_842_784));
        reply.extend(entry("utun3", 0x01, 2));
        reply.extend(entry("vmenet0", 0x06, 3));
        reply.extend([0; 50]); // a cut-off entry
        assert_eq!(
            interfaces(&reply),
            vec![Device {
                name: "en0".into(),
                read: 25_555_842_784,
                written: 7
            }]
        );
    }

    #[test]
    fn a_name_is_looked_up_again_after_exec() {
        let mut names = Names::default();
        let entry = |comm: &[u8]| {
            let mut padded = [0; kinfo::COMM_LEN];
            padded[..comm.len()].copy_from_slice(comm);
            // A PID that cannot exist, so the short name is used.
            kinfo::Entry {
                pid: i32::MAX,
                uid: 0,
                start: 1,
                comm: padded,
            }
        };
        assert_eq!(&*names.get(&entry(b"sh")), "sh");
        assert_eq!(&*names.get(&entry(b"vim")), "vim");
        names.forget_unused();
        assert_eq!(names.known.len(), 1);
        names.forget_unused();
        assert!(names.known.is_empty());
    }
}
