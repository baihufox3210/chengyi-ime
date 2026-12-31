use std::ffi::c_void;
use std::io::{self, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, ERROR_BROKEN_PIPE, ERROR_HANDLE_EOF, ERROR_IO_PENDING, ERROR_NO_DATA,
    ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, ERROR_PIPE_NOT_CONNECTED, GENERIC_READ, GENERIC_WRITE,
    GetLastError, HANDLE, INVALID_HANDLE_VALUE, LocalFree, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
    SDDL_REVISION_1, SE_KERNEL_OBJECT,
};
use windows_sys::Win32::Security::{
    DACL_SECURITY_INFORMATION, EqualSid, GetTokenInformation, OWNER_SECURITY_INFORMATION,
    PROTECTED_DACL_SECURITY_INFORMATION, PSID, SECURITY_ATTRIBUTES, SetKernelObjectSecurity,
    TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, OPEN_EXISTING,
    PIPE_ACCESS_DUPLEX, ReadFile, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, WriteFile,
};
use windows_sys::Win32::System::Diagnostics::Debug::{
    SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PeekNamedPipe, WaitNamedPipeW,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateMutexW, GetCurrentProcess, INFINITE, OpenProcessToken,
    PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling, ResetEvent, SetProcessInformation,
    WaitForSingleObject,
};

const PREFIX: &str = r"\\.\pipe\";
const BUFFER_SIZE: u32 = 16 * 1024;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn checked_handle(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        Err(io::Error::last_os_error())
    } else {
        // The caller has just obtained ownership from Win32.
        Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
    }
}

fn success(result: i32) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn code(error: &io::Error, expected: u32) -> bool {
    error.raw_os_error() == Some(expected as i32)
}

pub(super) struct Local(pub *mut c_void);
impl Drop for Local {
    fn drop(&mut self) {
        unsafe { LocalFree(self.0) };
    }
}

struct UserSid(Vec<usize>);
impl UserSid {
    fn current() -> io::Result<Self> {
        let mut token = null_mut();
        success(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) })?;
        let token = checked_handle(token)?;
        let mut size = 0;
        unsafe { GetTokenInformation(token.as_raw_handle(), TokenUser, null_mut(), 0, &mut size) };
        if size < std::mem::size_of::<TOKEN_USER>() as u32 {
            return Err(io::Error::last_os_error());
        }
        let mut storage = vec![0usize; (size as usize).div_ceil(std::mem::size_of::<usize>())];
        success(unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                storage.as_mut_ptr().cast(),
                size,
                &mut size,
            )
        })?;
        Ok(Self(storage))
    }

    fn ptr(&self) -> PSID {
        // TOKEN_USER and the SID it references live in the aligned token buffer.
        unsafe { (*self.0.as_ptr().cast::<TOKEN_USER>()).User.Sid }
    }

    fn text(&self) -> io::Result<String> {
        let mut sid = null_mut();
        success(unsafe { ConvertSidToStringSidW(self.ptr(), &mut sid) })?;
        let _owned = Local(sid.cast());
        let len = (0..).find(|&i| unsafe { *sid.add(i) } == 0).unwrap();
        Ok(String::from_utf16_lossy(unsafe {
            std::slice::from_raw_parts(sid, len)
        }))
    }
}

pub(super) fn endpoint() -> String {
    UserSid::current().and_then(|sid| sid.text()).map_or_else(
        |_| String::new(),
        |sid| format!("{PREFIX}{}-{sid}", crate::APP),
    )
}

fn pipe_name(endpoint: &str) -> io::Result<Vec<u16>> {
    if endpoint
        .strip_prefix(PREFIX)
        .is_none_or(|name| name.is_empty() || name.contains(['\0', '\\', '/']))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a local named pipe",
        ));
    }
    Ok(wide(endpoint))
}

fn verify_owner(handle: HANDLE, current: &UserSid) -> io::Result<()> {
    let mut owner = null_mut();
    let mut descriptor = null_mut();
    let result = unsafe {
        GetSecurityInfo(
            handle,
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut descriptor,
        )
    };
    let _owned = Local(descriptor);
    if result != 0 {
        return Err(io::Error::from_raw_os_error(result as i32));
    }
    if owner.is_null() || unsafe { EqualSid(owner, current.ptr()) } == 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "named pipe has a different owner",
        ));
    }
    Ok(())
}

pub fn connect(endpoint: &str) -> io::Result<Stream> {
    let name = pipe_name(endpoint)?;
    let current = UserSid::current()?;
    let open = || {
        checked_handle(unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                null_mut(),
            )
        })
    };
    let handle = match open() {
        Err(err) if code(&err, ERROR_PIPE_BUSY) => {
            success(unsafe { WaitNamedPipeW(name.as_ptr(), 15) })?;
            open()?
        }
        result => result?,
    };
    verify_owner(handle.as_raw_handle(), &current)?;
    Stream::new(handle)
}

#[derive(Debug)]
pub struct Listener {
    name: Vec<u16>,
    security: String,
    pending: Mutex<Option<OwnedHandle>>,
    _singleton: OwnedHandle,
}

impl Listener {
    fn instance(&self, first: bool) -> io::Result<OwnedHandle> {
        let (descriptor, attrs) = security_attributes(&self.security)?;
        let _descriptor = descriptor;
        let flags = PIPE_ACCESS_DUPLEX
            | FILE_FLAG_OVERLAPPED
            | if first {
                FILE_FLAG_FIRST_PIPE_INSTANCE
            } else {
                0
            };
        checked_handle(unsafe {
            CreateNamedPipeW(
                self.name.as_ptr(),
                flags,
                PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                BUFFER_SIZE,
                BUFFER_SIZE,
                10,
                &attrs,
            )
        })
    }

    fn accept(&self) -> io::Result<Stream> {
        let mut pending = self
            .pending
            .lock()
            .map_err(|_| io::Error::other("pipe listener lock poisoned"))?;
        let handle = match pending.take() {
            Some(handle) => handle,
            None => self.instance(false)?,
        };
        let stream = Stream::new(handle)?;
        let mut operation = stream.operation()?;
        if let Err(err) = success(unsafe { ConnectNamedPipe(stream.handle(), &mut operation) }) {
            if code(&err, ERROR_IO_PENDING) {
                stream.complete(&mut operation, INFINITE)?;
            } else if !code(&err, ERROR_PIPE_CONNECTED) && !code(&err, ERROR_NO_DATA) {
                // With ERROR_NO_DATA the client has already left, so reads report EOF.
                return Err(err);
            }
        }
        *pending = Some(self.instance(false)?);
        Ok(stream)
    }

    pub fn incoming(&self) -> impl Iterator<Item = io::Result<Stream>> + '_ {
        std::iter::from_fn(|| Some(self.accept()))
    }
}

fn security_attributes(policy: &str) -> io::Result<(Local, SECURITY_ATTRIBUTES)> {
    let mut descriptor = null_mut();
    success(unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide(policy).as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        )
    })?;
    Ok((
        Local(descriptor),
        SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        },
    ))
}

pub fn bind(endpoint: &str) -> io::Result<Listener> {
    let name = pipe_name(endpoint)?;
    let sid = UserSid::current()?.text()?;
    let security = format!("O:{sid}D:P(A;;GA;;;{sid})");
    let (_descriptor, attrs) = security_attributes(&security)?;
    let mutex = wide(&format!(
        r"Local\{}-listener-{}",
        crate::APP,
        &endpoint[PREFIX.len()..]
    ));
    let handle = unsafe { CreateMutexW(&attrs, 0, mutex.as_ptr()) };
    let existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    let singleton = checked_handle(handle)?;
    if existed {
        return Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            "named pipe listener already exists",
        ));
    }
    let mut listener = Listener {
        name,
        security,
        pending: Mutex::new(None),
        _singleton: singleton,
    };
    let first = listener.instance(true)?;
    *listener
        .pending
        .get_mut()
        .map_err(|_| io::Error::other("pipe listener lock poisoned"))? = Some(first);
    Ok(listener)
}

/// `bind` already refuses a second listener, so its mutex serves as the instance lock.
pub fn bind_exclusive(endpoint: &str) -> io::Result<(Listener, ())> {
    Ok((bind(endpoint)?, ()))
}

struct Pipe {
    handle: OwnedHandle,
    read_delay: AtomicU32,
    write_delay: AtomicU32,
    nonblocking: AtomicBool,
}

pub struct Stream {
    pipe: Arc<Pipe>,
    event: OwnedHandle,
}

impl Stream {
    fn new(handle: OwnedHandle) -> io::Result<Self> {
        Self::with_pipe(Arc::new(Pipe {
            handle,
            read_delay: AtomicU32::new(INFINITE),
            write_delay: AtomicU32::new(INFINITE),
            nonblocking: AtomicBool::new(false),
        }))
    }

    fn with_pipe(pipe: Arc<Pipe>) -> io::Result<Self> {
        Ok(Self {
            pipe,
            event: checked_handle(unsafe { CreateEventW(null(), 1, 0, null()) })?,
        })
    }

    fn handle(&self) -> HANDLE {
        self.pipe.handle.as_raw_handle()
    }

    pub fn try_clone(&self) -> io::Result<Self> {
        Self::with_pipe(self.pipe.clone())
    }

    pub fn shutdown(&self, _: std::net::Shutdown) -> io::Result<()> {
        success(unsafe { DisconnectNamedPipe(self.handle()) })
    }

    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.pipe
            .read_delay
            .store(delay(timeout), Ordering::Relaxed);
        Ok(())
    }

    pub fn set_write_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.pipe
            .write_delay
            .store(delay(timeout), Ordering::Relaxed);
        Ok(())
    }

    pub fn write_timeout(&self) -> io::Result<Option<Duration>> {
        let value = self.pipe.write_delay.load(Ordering::Relaxed);
        Ok((value != INFINITE).then(|| Duration::from_millis(u64::from(value))))
    }

    pub fn set_nonblocking(&self, nonblocking: bool) -> io::Result<()> {
        self.pipe.nonblocking.store(nonblocking, Ordering::Relaxed);
        Ok(())
    }

    fn operation(&self) -> io::Result<OVERLAPPED> {
        success(unsafe { ResetEvent(self.event.as_raw_handle()) })?;
        Ok(OVERLAPPED {
            hEvent: self.event.as_raw_handle(),
            ..Default::default()
        })
    }

    fn complete(&self, operation: &mut OVERLAPPED, delay: u32) -> io::Result<usize> {
        let wait = unsafe { WaitForSingleObject(operation.hEvent, delay) };
        let mut transferred = 0;
        if wait == WAIT_OBJECT_0 {
            success(unsafe { GetOverlappedResult(self.handle(), operation, &mut transferred, 0) })?;
            return Ok(transferred as usize);
        }
        let err = if wait == WAIT_TIMEOUT {
            io::ErrorKind::TimedOut.into()
        } else {
            io::Error::last_os_error()
        };
        // Wait for cancellation to retire the request before releasing its stack storage.
        unsafe { CancelIoEx(self.handle(), operation) };
        let completed =
            unsafe { GetOverlappedResult(self.handle(), operation, &mut transferred, 1) };
        if completed != 0 {
            Ok(transferred as usize)
        } else {
            Err(err)
        }
    }

    fn transfer(
        &self,
        delay: &AtomicU32,
        begin: impl FnOnce(*mut u32, *mut OVERLAPPED) -> i32,
    ) -> io::Result<usize> {
        let mut operation = self.operation()?;
        let mut transferred = 0;
        match success(begin(&mut transferred, &mut operation)) {
            Err(err) if code(&err, ERROR_IO_PENDING) => self.complete(
                &mut operation,
                if self.pipe.nonblocking.load(Ordering::Relaxed) {
                    0
                } else {
                    delay.load(Ordering::Relaxed)
                },
            ),
            Err(err) => Err(err),
            Ok(()) => Ok(transferred as usize),
        }
    }
}

fn delay(timeout: Option<Duration>) -> u32 {
    timeout.map_or(INFINITE, |time| {
        let ms = time.as_nanos().div_ceil(1_000_000);
        ms.min(u128::from(INFINITE - 1)) as u32
    })
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let result = (|| {
            let mut len = buf.len().min(u32::MAX as usize) as u32;
            if self.pipe.nonblocking.load(Ordering::Relaxed) {
                let mut ready = 0;
                success(unsafe {
                    PeekNamedPipe(
                        self.handle(),
                        null_mut(),
                        0,
                        null_mut(),
                        &mut ready,
                        null_mut(),
                    )
                })?;
                if ready == 0 {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                len = len.min(ready);
            }
            self.transfer(&self.pipe.read_delay, |n, op| unsafe {
                ReadFile(self.handle(), buf.as_mut_ptr(), len, n, op)
            })
        })();
        match result {
            Err(err)
                if [
                    ERROR_BROKEN_PIPE,
                    ERROR_HANDLE_EOF,
                    ERROR_NO_DATA,
                    ERROR_PIPE_NOT_CONNECTED,
                ]
                .iter()
                .any(|&e| code(&err, e)) =>
            {
                Ok(0)
            }
            result => result,
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.transfer(&self.pipe.write_delay, |count, op| unsafe {
            WriteFile(
                self.handle(),
                buf.as_ptr(),
                buf.len().min(u32::MAX as usize) as u32,
                count,
                op,
            )
        })
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Keeps typed text out of crash dumps and other programs of the same user from reading it
/// in memory. The owner entry also withholds the right to undo this.
pub(super) fn harden_process() -> io::Result<()> {
    unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX) };
    // PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE
    const LIMITED: &str = "0x101001";
    let sid = UserSid::current()?.text()?;
    let (descriptor, _) = security_attributes(&format!(
        "D:P(A;;GA;;;SY)(A;;{LIMITED};;;BA)(A;;{LIMITED};;;OW)(A;;{LIMITED};;;{sid})"
    ))?;
    success(unsafe {
        SetKernelObjectSecurity(
            GetCurrentProcess(),
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            descriptor.0,
        )
    })
}

pub(super) fn disable_power_throttling() -> io::Result<()> {
    // Naming the policy without turning it on opts out of the automatic one.
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: 0,
    };
    success(unsafe {
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            (&raw const state).cast(),
            std::mem::size_of_val(&state) as u32,
        )
    })
}

pub(super) fn protect_key(input: &[u8], decrypt: bool) -> io::Result<zeroize::Zeroizing<Vec<u8>>> {
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };
    use zeroize::Zeroize;
    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(input.len()).map_err(io::Error::other)?,
        pbData: input.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    let result = unsafe {
        if decrypt {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    success(result)?;
    let _owned = Local(output.pbData.cast());
    if output.pbData.is_null() || output.cbData == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "empty DPAPI key",
        ));
    }
    let bytes = unsafe { std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize) };
    let protected = zeroize::Zeroizing::new(bytes.to_vec());
    bytes.zeroize();
    Ok(protected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipe_round_trip_and_timeout() {
        let name = format!("{}-pipe-test-{}", endpoint(), std::process::id());
        let listener = bind(&name).unwrap();
        assert!(bind(&name).is_err());
        let mut client = connect(&name).unwrap();
        let mut server = listener.incoming().next().unwrap().unwrap();
        client
            .set_read_timeout(Some(Duration::from_millis(15)))
            .unwrap();
        let mut reply = [0; 4];
        assert_eq!(
            client.read(&mut reply).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        client.write_all(b"ping").unwrap();
        server.read_exact(&mut reply).unwrap();
        assert_eq!(&reply, b"ping");
        server.try_clone().unwrap().write_all(b"pong").unwrap();
        client.read_exact(&mut reply).unwrap();
        assert_eq!(&reply, b"pong");
        client.set_nonblocking(true).unwrap();
        assert_eq!(
            client.read(&mut reply).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn released_pages_leave_the_working_set_and_read_back() {
        use windows_sys::Win32::System::ProcessStatus::{
            PSAPI_WORKING_SET_EX_INFORMATION, QueryWorkingSetEx,
        };
        let path = std::env::temp_dir().join(format!("chengyi-pages-{}", std::process::id()));
        std::fs::write(&path, vec![7; 1 << 20]).unwrap();
        let file = crate::mapped::MappedFile::open(&path).unwrap();
        let bytes: &[u8] = file.as_ref();
        let resident = || {
            let mut pages: Vec<_> = bytes
                .chunks(4096)
                .map(|page| PSAPI_WORKING_SET_EX_INFORMATION {
                    VirtualAddress: page.as_ptr().cast_mut().cast(),
                    ..Default::default()
                })
                .collect();
            success(unsafe {
                QueryWorkingSetEx(
                    GetCurrentProcess(),
                    pages.as_mut_ptr().cast(),
                    std::mem::size_of_val(pages.as_slice()) as u32,
                )
            })
            .unwrap();
            // The lowest bit of the attributes says whether the page is resident.
            let valid = |page: &&PSAPI_WORKING_SET_EX_INFORMATION| unsafe {
                page.VirtualAttributes.Flags & 1 != 0
            };
            pages.iter().filter(valid).count()
        };
        assert!(bytes.iter().all(|&b| b == 7));
        assert_eq!(resident(), 256);
        file.release_pages();
        assert_eq!(resident(), 0);
        assert!(bytes.iter().all(|&b| b == 7));
        drop(file);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn power_throttling_can_be_turned_off() {
        disable_power_throttling().unwrap();
    }

    #[test]
    fn dpapi_protects_the_history_key() {
        let raw = [42; 32];
        let blob = protect_key(&raw, false).unwrap();
        assert_ne!(blob.as_slice(), raw);
        assert_eq!(protect_key(&blob, true).unwrap().as_slice(), raw);
    }

    /// Elevated CI shells pass this on enabled, and it bypasses every process DACL.
    fn drop_debug_privilege() {
        use windows_sys::Win32::Security::{
            AdjustTokenPrivileges, LookupPrivilegeValueW, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
        };
        let mut token = null_mut();
        success(unsafe {
            OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token)
        })
        .unwrap();
        let token = checked_handle(token).unwrap();
        let mut privileges = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            ..Default::default()
        };
        success(unsafe {
            LookupPrivilegeValueW(
                null(),
                wide("SeDebugPrivilege").as_ptr(),
                &mut privileges.Privileges[0].Luid,
            )
        })
        .unwrap();
        // Zero attributes disable the privilege; not holding it at all also succeeds.
        success(unsafe {
            AdjustTokenPrivileges(
                token.as_raw_handle(),
                0,
                &privileges,
                0,
                null_mut(),
                null_mut(),
            )
        })
        .unwrap();
    }

    #[test]
    fn hardened_processes_can_be_stopped_but_not_read() {
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_TERMINATE, PROCESS_VM_READ,
        };
        drop_debug_privilege();
        harden_process().unwrap();
        let open = |access| {
            checked_handle(unsafe { OpenProcess(access, 0, std::process::id()) }).map(drop)
        };
        assert_eq!(
            open(PROCESS_VM_READ).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        open(PROCESS_TERMINATE).unwrap();
    }
}
