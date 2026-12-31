// SPDX-License-Identifier: MIT
//! Windows exposes ICMP echo through IP Helper, not SOCK_DGRAM/IPPROTO_ICMP.
use super::*;
use std::ptr;
use windows_sys::Win32::{
    Foundation::{HANDLE, INVALID_HANDLE_VALUE},
    NetworkManagement::IpHelper::*,
    Networking::WinSock::{AF_INET6, SOCKADDR_IN6},
};

static ACTIVE_ECHO: AtomicUsize = AtomicUsize::new(0);

struct EchoHandle(HANDLE);
impl Drop for EchoHandle {
    fn drop(&mut self) {
        // SAFETY: one successful Icmp[6]CreateFile, no pending I/O.
        unsafe {
            IcmpCloseHandle(self.0);
        }
    }
}

fn sockaddr6(addr: std::net::SocketAddrV6) -> SOCKADDR_IN6 {
    let mut result = SOCKADDR_IN6 {
        sin6_family: AF_INET6,
        ..Default::default()
    };
    result.sin6_addr.u.Byte = addr.ip().octets();
    result.Anonymous.sin6_scope_id = addr.scope_id();
    result
}

fn failure(code: u32) -> Failure {
    if code == IP_REQ_TIMED_OUT {
        error(ErrorKind::Timeout, "ICMP reply timed out")
    } else {
        io_error(
            ErrorKind::Connect,
            io::Error::from_raw_os_error(code as i32),
        )
    }
}

pub(super) fn ping(
    address: SocketAddr,
    sequence: u16,
    packet_size: u16,
    network: &dyn NetworkBinding,
    context: &Context<'_>,
) -> Result<Observation, Failure> {
    let overhead = if address.is_ipv6() { 48 } else { 28 };
    let size = packet_size
        .checked_sub(overhead)
        .ok_or_else(|| error(ErrorKind::InvalidResponse, "ICMP packet too small"))?;
    // Select a source using the same interface binding as DNS. UDP connect
    // only consults the route table, it never transmits a datagram.
    let socket = datagram(address.ip(), Protocol::UDP, network)?;
    let mut target = address;
    target.set_port(9);
    let source = socket
        .connect(target)
        .and_then(|_| socket.local_addr())
        .map_err(|e| io_error(ErrorKind::Connect, e))?;
    let deadline = context.deadline;
    blocking_probe(context, &ACTIVE_ECHO, "vault-diagnostic-icmp", move || {
        let mut data = vec![0u8; usize::from(size)];
        if data.len() >= 2 {
            data[..2].copy_from_slice(&sequence.to_be_bytes());
        }
        let bytes =
            size_of::<ICMP_ECHO_REPLY>().max(size_of::<ICMPV6_ECHO_REPLY_LH>()) + data.len() + 8;
        // Aligned storage for either native header, the payload and a possible ICMP error.
        let mut reply = vec![0u64; bytes.div_ceil(8)];
        let buffer = reply.as_mut_ptr().cast();
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(failure(IP_REQ_TIMED_OUT));
        }
        let timeout = remaining.as_millis().max(1) as u32;
        // SAFETY: null event/APC select synchronous I/O. All buffers and addresses
        // live on this worker through completion even if the caller cancels.
        unsafe {
            let raw = if address.is_ipv6() {
                Icmp6CreateFile()
            } else {
                IcmpCreateFile()
            };
            if raw == INVALID_HANDLE_VALUE || raw.is_null() {
                return Err(io_error(ErrorKind::Unavailable, io::Error::last_os_error()));
            }
            let handle = EchoHandle(raw);
            let count = match (source, address) {
                (SocketAddr::V4(src), SocketAddr::V4(dst)) => {
                    let options = IP_OPTION_INFORMATION {
                        Ttl: 64,
                        Flags: IP_FLAG_DF as u8,
                        ..Default::default()
                    };
                    IcmpSendEcho2Ex(
                        handle.0,
                        ptr::null_mut(),
                        None,
                        ptr::null(),
                        u32::from_ne_bytes(src.ip().octets()),
                        u32::from_ne_bytes(dst.ip().octets()),
                        data.as_ptr().cast(),
                        size,
                        &options,
                        buffer,
                        bytes as u32,
                        timeout,
                    )
                }
                (SocketAddr::V6(src), SocketAddr::V6(dst)) => Icmp6SendEcho2(
                    handle.0,
                    ptr::null_mut(),
                    None,
                    ptr::null(),
                    &sockaddr6(src),
                    &sockaddr6(dst),
                    data.as_ptr().cast(),
                    size,
                    ptr::null(),
                    buffer,
                    bytes as u32,
                    timeout,
                ),
                _ => return Err(error(ErrorKind::Unavailable, "ICMP source family mismatch")),
            };
            if count == 0 {
                return Err(failure(windows_sys::Win32::Foundation::GetLastError()));
            }
            let (status, rtt) = if address.is_ipv6() {
                let row = &*buffer.cast::<ICMPV6_ECHO_REPLY_LH>();
                (row.Status, row.RoundTripTime)
            } else {
                let row = &*buffer.cast::<ICMP_ECHO_REPLY>();
                (row.Status, row.RoundTripTime)
            };
            if status != IP_SUCCESS {
                return Err(failure(status));
            }
            Ok(Observation::Ping { rtt_ms: rtt.into() })
        }
    })
}
