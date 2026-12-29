//! Narrow Win32 boundary. Only the current user's default LAN connection.
use super::proxy::{Backend, Settings};
use happrs::engine::EngineError as Error;
use std::mem::size_of;
use windows::{
    Win32::{
        Foundation::{ERROR_INSUFFICIENT_BUFFER, GlobalFree, HGLOBAL},
        NetworkManagement::IpHelper::{GetExtendedTcpTable, TCP_TABLE_OWNER_PID_LISTENER},
        Networking::WinInet::*,
    },
    core::PWSTR,
};

pub struct Windows;
fn list(options: &mut [INTERNET_PER_CONN_OPTIONW]) -> INTERNET_PER_CONN_OPTION_LISTW {
    INTERNET_PER_CONN_OPTION_LISTW {
        dwSize: size_of::<INTERNET_PER_CONN_OPTION_LISTW>() as u32,
        dwOptionCount: options.len() as u32,
        pOptions: options.as_mut_ptr(),
        ..Default::default()
    }
}
fn option(key: INTERNET_PER_CONN) -> INTERNET_PER_CONN_OPTIONW {
    INTERNET_PER_CONN_OPTIONW {
        dwOption: key,
        ..Default::default()
    }
}
impl Backend for Windows {
    fn read(&self) -> Result<Settings, Error> {
        let mut options = [
            option(INTERNET_PER_CONN(INTERNET_PER_CONN_FLAGS_UI)),
            option(INTERNET_PER_CONN_PROXY_SERVER),
            option(INTERNET_PER_CONN_PROXY_BYPASS),
        ];
        let mut data = list(&mut options);
        let mut size = data.dwSize;
        // SAFETY: data points at three live options. On success WinINet returns
        // a DWORD and two nullable GlobalAlloc-allocated, terminated strings.
        unsafe {
            InternetQueryOptionW(
                None,
                INTERNET_OPTION_PER_CONNECTION_OPTION,
                Some((&raw mut data).cast()),
                &mut size,
            )
            .map_err(|_| Error::Proxy)?;
            let take = |p: PWSTR| {
                if p.is_null() {
                    return Ok(String::new());
                }
                let value = p.to_string().map_err(|_| Error::Proxy);
                let _ = GlobalFree(Some(HGLOBAL(p.0.cast())));
                value
            };
            let server = take(options[1].Value.pszValue);
            let bypass = take(options[2].Value.pszValue);
            Ok(Settings {
                flags: options[0].Value.dwValue,
                server: server?,
                bypass: bypass?,
            })
        }
    }
    fn write(&self, current: &Settings, desired: &Settings) -> Result<(), Error> {
        let mut options = Vec::new();
        if desired.flags != current.flags {
            let mut item = option(INTERNET_PER_CONN_FLAGS);
            item.Value.dwValue = desired.flags;
            options.push(item);
        }
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
        let mut server = wide(&desired.server);
        let mut bypass = wide(&desired.bypass);
        if desired.server != current.server {
            let mut item = option(INTERNET_PER_CONN_PROXY_SERVER);
            item.Value.pszValue = PWSTR(server.as_mut_ptr());
            options.push(item);
        }
        if desired.bypass != current.bypass {
            let mut item = option(INTERNET_PER_CONN_PROXY_BYPASS);
            item.Value.pszValue = PWSTR(bypass.as_mut_ptr());
            options.push(item);
        }
        if !options.is_empty() {
            let data = list(&mut options);
            // SAFETY: options and their two terminated UTF-16 buffers outlive this synchronous call.
            unsafe {
                InternetSetOptionW(
                    None,
                    INTERNET_OPTION_PER_CONNECTION_OPTION,
                    Some((&raw const data).cast()),
                    data.dwSize,
                )
            }
            .map_err(|_| Error::Proxy)?;
        }
        // SAFETY: these two notifications have no parameter buffer.
        unsafe {
            InternetSetOptionW(None, INTERNET_OPTION_SETTINGS_CHANGED, None, 0)
                .and_then(|_| InternetSetOptionW(None, INTERNET_OPTION_REFRESH, None, 0))
        }
        .map_err(|_| Error::Proxy)
    }
}

/// Read the IPv4 listener table as DWORDs, without dereferencing a variable-length struct.
pub fn owns<const N: usize>(pid: u32, ports: [u16; N]) -> Result<bool, Error> {
    let mut buffer = vec![0u32; 1024];
    for _ in 0..4 {
        let mut size = (buffer.len() * 4) as u32;
        // SAFETY: a DWORD-aligned initialized buffer with exactly size bytes.
        // AF_INET (2), TCP_TABLE_OWNER_PID_LISTENER returns MIB_TCPTABLE_OWNER_PID.
        let result = unsafe {
            GetExtendedTcpTable(
                Some(buffer.as_mut_ptr().cast()),
                &mut size,
                false,
                2,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if result == ERROR_INSUFFICIENT_BUFFER.0 && size <= 16 * 1024 * 1024 {
            buffer.resize(size.div_ceil(4) as usize, 0);
            continue;
        }
        if result != 0 {
            return Err(Error::Protocol);
        }
        let rows = buffer[1..].chunks_exact(6).take(buffer[0] as usize);
        return Ok(ports.iter().all(|&port| {
            rows.clone().any(|r| {
                r[5] == pid
                    && r[1].to_ne_bytes() == [127, 0, 0, 1]
                    && u16::from_be(r[2] as u16) == port
            })
        }));
    }
    Err(Error::Protocol)
}
pub fn online() -> bool {
    let mut flags = INTERNET_CONNECTION::default();
    // SAFETY: the API writes one flags value and does not retain the pointer.
    unsafe { InternetGetConnectedState(&mut flags, None).is_ok() }
}

pub fn echo(ip: std::net::Ipv4Addr) -> Option<u32> {
    use windows::Win32::NetworkManagement::IpHelper::{
        ICMP_ECHO_REPLY, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho,
    };
    let bytes = [0u8; 16];
    let mut reply = [0u64; 32];
    let addr = u32::from_ne_bytes(ip.octets());
    // SAFETY: synchronous call, aligned reply space for header, data and ICMP error;
    // no pointer fields from the response are dereferenced. Close the handle once.
    unsafe {
        let handle = IcmpCreateFile().ok()?;
        let n = IcmpSendEcho(
            handle,
            addr,
            bytes.as_ptr().cast(),
            bytes.len() as u16,
            None,
            reply.as_mut_ptr().cast(),
            size_of::<[u64; 32]>() as u32,
            2500,
        );
        let _ = IcmpCloseHandle(handle);
        if n == 0 {
            return None;
        }
        let result = &*reply.as_ptr().cast::<ICMP_ECHO_REPLY>();
        (result.Status == 0 && result.Address == addr).then_some(result.RoundTripTime)
    }
}
