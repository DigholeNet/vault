// SPDX-License-Identifier: MIT
//! Wintun's ring pointers never escape this module. Only the pump owns the adapter.
use std::{io, os::windows::ffi::OsStrExt, ptr};
use windows_sys::Win32::{
    Foundation::{
        ERROR_BUFFER_OVERFLOW, ERROR_NO_MORE_ITEMS, FreeLibrary, HANDLE, HMODULE, WAIT_FAILED,
    },
    NetworkManagement::Ndis::NET_LUID_LH,
    System::{
        LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
        Threading::WaitForSingleObject,
    },
};

// Pin the AMD64 DLL from the official 0.14.1 archive. Deny concurrent
// writes and deletes from verification through LoadLibraryExW.
fn verified_dll(path: &std::path::Path) -> io::Result<std::fs::File> {
    use std::{io::Read, os::windows::fs::OpenOptionsExt};
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(path)?;
    let mut bytes = Vec::new();
    (&mut file).take(427553).read_to_end(&mut bytes)?;
    let digest = ring::digest::digest(&ring::digest::SHA256, &bytes);
    if hex::encode(digest) != "e5da8447dc2c320edc0fc52fa01885c103de8c118481f683643cacc3220dafce" {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected official Wintun 0.14.1 AMD64 DLL",
        ));
    }
    Ok(file)
}

struct Library(HMODULE);
impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: all handles are closed before the module is released.
        unsafe {
            FreeLibrary(self.0);
        }
    }
}

// Signatures match the official Wintun 0.14.1 header, including WINAPI on x64.
macro_rules! exports {
    ($($name:ident: $ty:ty),+ $(,)?) => {
        #[allow(non_snake_case)]
        struct Api {
            $($name: $ty,)+
            _library: Library,
        }
        impl Api {
            fn load() -> io::Result<Self> {
                let path = std::env::current_exe()?.with_file_name("wintun.dll");
                let _verified = verified_dll(&path)?;
                let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
                // SAFETY: absolute, nul-terminated path in the installation directory.
                let module = unsafe { LoadLibraryExW(wide.as_ptr(), ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
                if module.is_null() { return Err(io::Error::last_os_error()); }
                let library = Library(module);
                Ok(Self {
                    $($name: {
                        // SAFETY: the symbol is looked up by its exact name; the library
                        // outlives all calls. Missing exports fail before adapter creation.
                        let symbol = unsafe { GetProcAddress(module, concat!(stringify!($name), "\0").as_ptr()) }
                            .ok_or_else(io::Error::last_os_error)?;
                        unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(symbol) }
                    },)+
                    _library: library,
                })
            }
        }
    }
}
exports! {
    WintunCreateAdapter: unsafe extern "system" fn(*const u16, *const u16, *const windows_sys::core::GUID) -> HANDLE,
    WintunCloseAdapter: unsafe extern "system" fn(HANDLE),
    WintunGetAdapterLUID: unsafe extern "system" fn(HANDLE, *mut NET_LUID_LH),
    WintunStartSession: unsafe extern "system" fn(HANDLE, u32) -> HANDLE,
    WintunEndSession: unsafe extern "system" fn(HANDLE),
    WintunGetReadWaitEvent: unsafe extern "system" fn(HANDLE) -> HANDLE,
    WintunReceivePacket: unsafe extern "system" fn(HANDLE, *mut u32) -> *mut u8,
    WintunReleaseReceivePacket: unsafe extern "system" fn(HANDLE, *const u8),
    WintunAllocateSendPacket: unsafe extern "system" fn(HANDLE, u32) -> *mut u8,
    WintunSendPacket: unsafe extern "system" fn(HANDLE, *const u8),
}

pub struct Tunnel {
    api: Api,
    adapter: HANDLE,
    session: HANDLE,
    pub luid: NET_LUID_LH,
}

impl Tunnel {
    pub fn open() -> io::Result<Self> {
        let api = Api::load()?;
        // SAFETY: create a fresh adapter, never take ownership of an existing one.
        unsafe {
            let name = windows_sys::w!("Vault");
            let adapter = (api.WintunCreateAdapter)(name, name, ptr::null());
            if adapter.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut luid = NET_LUID_LH::default();
            (api.WintunGetAdapterLUID)(adapter, &mut luid);
            let session = (api.WintunStartSession)(adapter, 4 * 1024 * 1024);
            if session.is_null() {
                let error = io::Error::last_os_error();
                (api.WintunCloseAdapter)(adapter);
                return Err(error);
            }
            Ok(Self {
                api,
                adapter,
                session,
                luid,
            })
        }
    }

    pub fn receive(&self) -> io::Result<Option<Vec<u8>>> {
        let mut len = 0;
        // SAFETY: the ring owns this slice until release. Core takes an owned copy.
        unsafe {
            let data = (self.api.WintunReceivePacket)(self.session, &mut len);
            if data.is_null() {
                let e = io::Error::last_os_error();
                if e.raw_os_error() == Some(ERROR_NO_MORE_ITEMS as i32) {
                    return Ok(None);
                }
                return Err(e);
            }
            let bytes = std::slice::from_raw_parts(data, len as usize).to_vec();
            (self.api.WintunReleaseReceivePacket)(self.session, data);
            Ok(Some(bytes))
        }
    }

    pub fn wait(&self) -> io::Result<()> {
        // SAFETY: the wait event is borrowed from the live session.
        unsafe {
            let event = (self.api.WintunGetReadWaitEvent)(self.session);
            if WaitForSingleObject(event, 5) == WAIT_FAILED {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }

    pub fn send(&self, packet: &[u8]) -> io::Result<bool> {
        if packet.is_empty() || packet.len() > 65535 {
            return Ok(false);
        }
        // SAFETY: copy exactly the requested number of bytes and submit once.
        unsafe {
            let to = (self.api.WintunAllocateSendPacket)(self.session, packet.len() as u32);
            if to.is_null() {
                let e = io::Error::last_os_error();
                if e.raw_os_error() == Some(ERROR_BUFFER_OVERFLOW as i32) {
                    return Ok(false);
                }
                return Err(e);
            }
            ptr::copy_nonoverlapping(packet.as_ptr(), to, packet.len());
            (self.api.WintunSendPacket)(self.session, to);
        }
        Ok(true)
    }
}
impl Drop for Tunnel {
    fn drop(&mut self) {
        // SAFETY: the owner is unique and no packet remains borrowed.
        unsafe {
            (self.api.WintunEndSession)(self.session);
            (self.api.WintunCloseAdapter)(self.adapter);
        }
    }
}
