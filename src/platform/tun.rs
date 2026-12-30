//! Windows TUN lease. Only the handle we created can delete an adapter.
//! Never rewrite the host's default routes or DNS on other interfaces.
use happrs::engine::{EngineError as Error, tun::Plan};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::c_void,
    fs::File,
    net::IpAddr,
    path::Path,
    ptr,
};
use windows::{
    Win32::{
        Foundation::{ERROR_BUFFER_OVERFLOW, FreeLibrary, HMODULE},
        NetworkManagement::{
            IpHelper::*,
            Ndis::{IfOperStatusUp, NET_LUID_LH},
        },
        Networking::WinSock::*,
        System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    },
    core::{HSTRING, s, w},
};

#[link(name = "shell32")]
unsafe extern "system" {
    fn IsUserAnAdmin() -> i32;
}

#[derive(Default, PartialEq, Eq, Clone)]
pub(crate) struct Network {
    named: Option<u64>,
    up: bool,
    dns: BTreeMap<u64, Vec<IpAddr>>,
    routes: BTreeSet<(u64, String, IpAddr, u32)>,
}
fn ip(a: &SOCKADDR_INET) -> Result<IpAddr, Error> {
    // SAFETY: IP Helper supplies the union discriminator for each address.
    unsafe {
        match a.si_family {
            AF_INET => Ok(a.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes().into()),
            AF_INET6 => Ok(a.Ipv6.sin6_addr.u.Byte.into()),
            _ => Err(Error::TunNetwork),
        }
    }
}
struct Table(*mut MIB_IPFORWARD_TABLE2);
impl Drop for Table {
    fn drop(&mut self) {
        // SAFETY: obtained from one successful GetIpForwardTable2.
        unsafe { FreeMibTable(self.0.cast()) }
    }
}
impl Network {
    #[cfg(test)]
    pub(crate) fn active_tunnel(&self, plan: &Plan) -> bool {
        self.named.is_some_and(|id| self.ready(id, plan))
    }
    pub(crate) fn read() -> Result<Self, Error> {
        Self::snapshot(GET_ADAPTERS_ADDRESSES_FLAGS(0))
    }
    fn snapshot(flags: GET_ADAPTERS_ADDRESSES_FLAGS) -> Result<Self, Error> {
        let mut network = Self::default();
        let mut size = 16384;
        let mut buf;
        loop {
            if size == 0 || size > 16 * 1024 * 1024 {
                return Err(Error::TunNetwork);
            }
            buf = vec![0u64; (size as usize).div_ceil(8)];
            // SAFETY: aligned, writable storage for at least size bytes.
            let status = unsafe {
                GetAdaptersAddresses(0, flags, None, Some(buf.as_mut_ptr().cast()), &mut size)
            };
            if status == ERROR_BUFFER_OVERFLOW.0 {
                continue;
            }
            if status != 0 {
                return Err(Error::TunNetwork);
            }
            break;
        }
        // SAFETY: the OS-owned linked lists and terminated names reside in buf,
        // which stays alive and stationary throughout traversal.
        unsafe {
            let mut next = buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
            while let Some(a) = next.as_ref() {
                next = a.Next;
                let id = a.Luid.Value;
                if !a.FriendlyName.is_null()
                    && a.FriendlyName
                        .to_string()
                        .is_ok_and(|n| n.eq_ignore_ascii_case("HappRS-TUN"))
                {
                    network.named = Some(id);
                    network.up = a.OperStatus == IfOperStatusUp;
                }
                let mut server = a.FirstDnsServerAddress;
                while let Some(d) = server.as_ref() {
                    server = d.Next;
                    let addr = d.Address;
                    if addr.lpSockaddr.is_null() || addr.iSockaddrLength <= 0 {
                        continue;
                    }
                    let mut raw = SOCKADDR_INET::default();
                    ptr::copy_nonoverlapping(
                        addr.lpSockaddr.cast::<u8>(),
                        (&raw mut raw).cast::<u8>(),
                        (addr.iSockaddrLength as usize).min(size_of::<SOCKADDR_INET>()),
                    );
                    network.dns.entry(id).or_default().push(ip(&raw)?);
                }
            }
            let mut ptr = ptr::null_mut();
            GetIpForwardTable2(AF_UNSPEC, &mut ptr)
                .ok()
                .map_err(|_| Error::TunNetwork)?;
            let table = Table(ptr);
            // The trailing variable-sized table has NumEntries initialized rows.
            let rows = std::slice::from_raw_parts(
                (&raw const (*table.0).Table).cast::<MIB_IPFORWARD_ROW2>(),
                (*table.0).NumEntries as usize,
            );
            for r in rows {
                let p = r.DestinationPrefix;
                network.routes.insert((
                    r.InterfaceLuid.Value,
                    format!("{}/{}", ip(&p.Prefix)?, p.PrefixLength),
                    ip(&r.NextHop)?,
                    r.Metric,
                ));
            }
        }
        Ok(network)
    }
    fn check(&self, plan: &Plan, admin: bool, ipv6: bool) -> Result<(), Error> {
        if !admin {
            return Err(Error::TunAdmin);
        }
        if plan.dual() && !ipv6 {
            return Err(Error::TunIpv6);
        }
        if self.named.is_some()
            || self.routes.iter().any(|(_, p, _, _)| {
                plan.routes().contains(&p.as_str())
                    || p == "172.30.255.0/30"
                    || (plan.dual() && p == "fd76:4852::/126")
            })
        {
            return Err(Error::TunBusy);
        }
        Ok(())
    }
    fn ready(&self, id: u64, plan: &Plan) -> bool {
        self.named == Some(id)
            && self.up
            && self.dns.get(&id).is_some_and(|v| v.contains(&plan.dns()))
            && plan.routes().iter().all(|route| {
                self.routes
                    .iter()
                    .any(|(i, p, _, _)| *i == id && p == route)
            })
    }
    fn released(&self, id: u64) -> bool {
        self.named != Some(id)
            && !self.dns.contains_key(&id)
            && !self.routes.iter().any(|r| r.0 == id)
    }
}
type Open = unsafe extern "system" fn(*const u16) -> *mut c_void;
type Create =
    unsafe extern "system" fn(*const u16, *const u16, *const windows::core::GUID) -> *mut c_void;
type Close = unsafe extern "system" fn(*mut c_void);
type Luid = unsafe extern "system" fn(*mut c_void, *mut NET_LUID_LH);
struct Module(HMODULE);
impl Drop for Module {
    fn drop(&mut self) {
        // SAFETY: one reference from LoadLibraryExW.
        unsafe {
            let _ = FreeLibrary(self.0);
        }
    }
}
struct Adapter {
    handle: *mut c_void,
    close: Close,
}
// SAFETY: Windows DLL references are process-wide and may be freed on another thread.
unsafe impl Send for Module {}
// SAFETY: Wintun adapter handles are not thread-affine. One exclusive owner.
unsafe impl Send for Adapter {}
impl Drop for Adapter {
    fn drop(&mut self) {
        // SAFETY: only called for our own successful Create, before unloading.
        unsafe { (self.close)(self.handle) }
    }
}
pub struct Tunnel {
    adapter: Option<Adapter>,
    _module: Module,
    _file: File,
    id: u64,
    before: Network,
    pub plan: Plan,
}
impl Tunnel {
    pub fn open(path: &Path, file: File, plan: Plan) -> Result<Self, Error> {
        // SAFETY: shell32 membership query takes no parameters.
        let admin = unsafe { IsUserAnAdmin() != 0 };
        if !admin {
            return Err(Error::TunAdmin);
        }
        let before = Network::read()?;
        let disabled = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
            .open_subkey(r"SYSTEM\CurrentControlSet\Services\Tcpip6\Parameters")
            .and_then(|k| k.get_value::<u32, _>("DisabledComponents"))
            .unwrap_or(0);
        #[cfg(test)]
        {
            let all = Network::snapshot(GAA_FLAG_INCLUDE_ALL_INTERFACES)?;
            println!(
                "Preflight: name={}, all={}, up={}, split routes={}",
                before.named.is_some(),
                all.named.is_some(),
                before.up,
                before.routes.iter().filter(|r| r.1.ends_with("/1")).count()
            );
        }
        // SAFETY: absolute path to the pinned, write-locked x64 DLL. Signatures
        // match wintun.h, module and file outlive the adapter and all calls.
        unsafe {
            let module = Module(
                LoadLibraryExW(
                    &HSTRING::from(path.as_os_str()),
                    None,
                    LOAD_LIBRARY_SEARCH_SYSTEM32,
                )
                .map_err(|_| Error::TunDriver)?,
            );
            let symbol = |name| GetProcAddress(module.0, name).ok_or(Error::TunDriver);
            let create = std::mem::transmute::<unsafe extern "system" fn() -> isize, Create>(
                symbol(s!("WintunCreateAdapter"))?,
            );
            let close = std::mem::transmute::<unsafe extern "system" fn() -> isize, Close>(symbol(
                s!("WintunCloseAdapter"),
            )?);
            let luid = std::mem::transmute::<unsafe extern "system" fn() -> isize, Luid>(symbol(
                s!("WintunGetAdapterLUID"),
            )?);
            // A disconnected IP Helper record can outlive the driver device.
            // Never reuse an adapter opened by name. Wintun closes the borrowed
            // handle without deleting it and schedules its own orphan cleanup.
            let open = std::mem::transmute::<unsafe extern "system" fn() -> isize, Open>(symbol(
                s!("WintunOpenAdapter"),
            )?);
            let existing = open(w!("HappRS-TUN").0);
            if !existing.is_null() {
                close(existing);
                return Err(Error::TunBusy);
            }
            let mut before = before;
            if before.named.is_some() && !before.up {
                for _ in 0..30 {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    before = Network::read()?;
                    if before.named.is_none() {
                        break;
                    }
                }
            }
            before.check(&plan, admin, disabled & 16 == 0)?;
            let handle = create(w!("HappRS-TUN").0, w!("HappRS").0, ptr::null());
            if handle.is_null() {
                return Err(Error::TunDriver);
            }
            let adapter = Adapter { handle, close };
            let mut id = NET_LUID_LH::default();
            luid(handle, &mut id);
            Ok(Self {
                adapter: Some(adapter),
                _module: module,
                _file: file,
                id: id.Value,
                before,
                plan,
            })
        }
    }
    #[cfg(test)]
    pub(crate) fn baseline(&self) -> Network {
        self.before.clone()
    }
    pub fn ready(&self) -> Result<bool, Error> {
        Ok(Network::read()?.ready(self.id, &self.plan))
    }
    pub fn release(&mut self) -> Result<(), Error> {
        self.adapter.take();
        // Changes on other interfaces can be DHCP renewals or user edits.
        // Never replay stale data, even if an unrelated interface changed.
        let started = std::time::Instant::now();
        while started.elapsed() < std::time::Duration::from_secs(15) {
            if let Ok(now) = Network::read()
                && now.released(self.id)
                && self.before.released(self.id)
            {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        #[cfg(test)]
        if let Ok(now) = Network::read() {
            println!(
                "Cleanup pending: own name={}, DNS={}, routes={}, clear before={}",
                now.named == Some(self.id),
                now.dns.contains_key(&self.id),
                now.routes.iter().filter(|r| r.0 == self.id).count(),
                self.before.released(self.id)
            );
        }
        Err(Error::TunRecovery)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use happrs::engine::tun::Options;
    #[test]
    fn preflight_and_cleanup_are_scoped_to_our_interface() {
        let mut o = Options {
            enabled: true,
            dual: true,
            ..Default::default()
        };
        let dual = o.plan().unwrap().unwrap();
        let mut n = Network::default();
        assert_eq!(n.check(&dual, false, true), Err(Error::TunAdmin));
        assert_eq!(n.check(&dual, true, false), Err(Error::TunIpv6));
        o.dual = false;
        let p = o.plan().unwrap().unwrap();
        assert_eq!(n.check(&p, true, false), Ok(()));
        n.named = Some(7);
        assert_eq!(n.check(&p, true, true), Err(Error::TunBusy));
        n.up = true;
        n.dns.insert(7, vec![p.dns()]);
        assert!(!n.ready(7, &p));
        for route in p.routes() {
            n.routes.insert((7, route.to_string(), [0; 4].into(), 1));
        }
        assert!(n.ready(7, &p));
        assert!(!n.ready(8, &p));
        n.named = None;
        n.dns.clear();
        assert!(!n.released(7));
        n.routes.clear();
        n.dns.insert(9, vec![p.dns()]);
        assert!(n.released(7));
    }
}
