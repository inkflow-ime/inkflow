use std::{
    fs::File,
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::null_mut,
    thread,
};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::*, *},
    Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX},
    System::{Pipes::*, RemoteDesktop::ProcessIdToSessionId, Threading::*},
};

struct Descriptor(PSECURITY_DESCRIPTOR);
impl Drop for Descriptor {
    fn drop(&mut self) {
        unsafe {
            LocalFree(self.0);
        }
    }
}

// Only the current user may open a local pipe. Do not use the default pipe DACL.
fn descriptor() -> io::Result<Descriptor> {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = OwnedHandle::from_raw_handle(token);
        let mut buf = [0usize; 64];
        let mut used = 0;
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buf.as_mut_ptr().cast(),
            size_of_val(&buf) as u32,
            &mut used,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let user = &*buf.as_ptr().cast::<TOKEN_USER>();
        let mut sid = null_mut();
        if ConvertSidToStringSidA(user.User.Sid, &mut sid) == 0 {
            return Err(io::Error::last_os_error());
        }
        let id = std::ffi::CStr::from_ptr(sid.cast()).to_string_lossy();
        let acl = format!("D:P(A;;GA;;;{id})\0");
        LocalFree(sid.cast());
        let mut sd = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorA(
            acl.as_ptr(),
            1,
            &mut sd,
            null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Descriptor(sd))
    }
}

// Keep one aligned generation counter for the lifetime of this host.
// The text service maps it read-only, using the PID from its authenticated pipe.
pub fn route_counter() -> io::Result<&'static std::sync::atomic::AtomicU32> {
    use windows_sys::Win32::System::Memory::*;
    let sd = descriptor()?;
    let sa = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: 0,
    };
    let name = format!("Local\\InkFlowRoutes-{}\0", std::process::id());
    unsafe {
        let mapping = CreateFileMappingA(
            INVALID_HANDLE_VALUE,
            &sa,
            PAGE_READWRITE,
            0,
            4,
            name.as_ptr(),
        );
        if mapping.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mapping = OwnedHandle::from_raw_handle(mapping);
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let view = MapViewOfFile(mapping.as_raw_handle(), FILE_MAP_WRITE, 0, 0, 4);
        if view.Value.is_null() {
            return Err(io::Error::last_os_error());
        }
        // Keep the name open for TSF clients attaching later in this Host lifetime.
        std::mem::forget(mapping);
        Ok(&*view.Value.cast::<std::sync::atomic::AtomicU32>())
    }
}

pub fn accept(name: &str, serve: impl Fn(File, u64) + Clone + Send + 'static) -> io::Result<()> {
    let mut session = 0;
    if unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let name = format!(r"\\.\pipe\InkFlow-{name}-{session}");
    let name: Vec<_> = name.encode_utf16().chain([0]).collect();
    let sd = descriptor()?;
    let sa = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: 0,
    };
    for id in 0u64.. {
        let flags = if id == 0 {
            FILE_FLAG_FIRST_PIPE_INSTANCE
        } else {
            0
        };
        let handle = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX | flags,
                PIPE_REJECT_REMOTE_CLIENTS,
                64,
                65536,
                32768,
                0,
                &sa,
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            let err = io::Error::last_os_error();
            if id != 0 && err.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) {
                thread::sleep(std::time::Duration::from_millis(50));
                continue;
            }
            return Err(err);
        }
        let file = unsafe { File::from_raw_handle(handle) };
        if unsafe { ConnectNamedPipe(handle, null_mut()) } == 0 {
            match unsafe { GetLastError() } {
                ERROR_PIPE_CONNECTED => (),
                ERROR_NO_DATA => continue,
                e => return Err(io::Error::from_raw_os_error(e as i32)),
            }
        }
        let handle = serve.clone();
        thread::Builder::new().spawn(move || handle(file, id))?;
    }
    Ok(())
}
