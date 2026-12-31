use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

pub const APP: &str = "chengyi-ime";

#[cfg(windows)]
mod windows;

pub mod paths {
    use super::*;

    fn env_dir(var: &str) -> Option<PathBuf> {
        std::env::var_os(var)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    }

    fn home() -> PathBuf {
        env_dir("HOME").unwrap_or_else(|| PathBuf::from("."))
    }

    pub fn data_dir() -> PathBuf {
        #[cfg(target_os = "linux")]
        return env_dir("XDG_DATA_HOME")
            .unwrap_or_else(|| home().join(".local/share"))
            .join(APP);
        #[cfg(target_os = "macos")]
        return home().join("Library/Application Support").join(APP);
        #[cfg(windows)]
        return env_dir("LOCALAPPDATA").unwrap_or_else(home).join(APP);
        #[allow(unreachable_code)]
        home().join(format!(".{APP}"))
    }

    pub fn config_dir() -> PathBuf {
        #[cfg(target_os = "linux")]
        return env_dir("XDG_CONFIG_HOME")
            .unwrap_or_else(|| home().join(".config"))
            .join(APP);
        #[allow(unreachable_code)]
        data_dir()
    }

    pub fn system_data_dirs() -> Vec<PathBuf> {
        let mut v = vec![data_dir()];
        #[cfg(windows)]
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            v.push(dir.to_owned());
        }
        #[cfg(target_os = "linux")]
        {
            let dirs = std::env::var("XDG_DATA_DIRS")
                .unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
            v.extend(
                dirs.split(':')
                    .filter(|d| !d.is_empty())
                    .map(|d| PathBuf::from(d).join(APP)),
            );
        }
        v
    }

    pub fn find_data(name: &str) -> Option<PathBuf> {
        system_data_dirs()
            .into_iter()
            .map(|d| d.join(name))
            .find(|p| p.exists())
    }

    pub fn find_data_any(names: &[&str]) -> Option<PathBuf> {
        system_data_dirs()
            .into_iter()
            .flat_map(|d| names.iter().map(move |n| d.join(n)))
            .find(|p| p.exists())
    }

    pub fn ipc_endpoint() -> String {
        #[cfg(unix)]
        {
            let dir = env_dir("XDG_RUNTIME_DIR").unwrap_or_else(|| {
                let uid = unsafe { libc::geteuid() };
                std::env::temp_dir().join(format!("{APP}-{uid}"))
            });
            dir.join(format!("{APP}.sock"))
                .to_string_lossy()
                .into_owned()
        }
        #[cfg(windows)]
        return super::windows::endpoint();
    }
}

pub mod mapped {
    use std::io;
    use std::path::Path;

    pub struct MappedFile {
        #[cfg(any(unix, windows))]
        ptr: *mut std::ffi::c_void,
        #[cfg(any(unix, windows))]
        len: usize,
        #[cfg(not(any(unix, windows)))]
        data: Vec<u8>,
    }

    unsafe impl Send for MappedFile {}
    unsafe impl Sync for MappedFile {}

    impl MappedFile {
        #[cfg(unix)]
        pub fn open(path: &Path) -> io::Result<Self> {
            use std::os::fd::AsRawFd;
            let file = std::fs::File::open(path)?;
            let len = usize::try_from(file.metadata()?.len())
                .map_err(|_| io::Error::other("檔案太大，無法映射"))?;
            if len == 0 {
                return Ok(MappedFile {
                    ptr: std::ptr::null_mut(),
                    len: 0,
                });
            }
            let ptr = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    len,
                    libc::PROT_READ,
                    libc::MAP_PRIVATE,
                    file.as_raw_fd(),
                    0,
                )
            };
            if ptr == libc::MAP_FAILED {
                return Err(io::Error::last_os_error());
            }
            unsafe { libc::madvise(ptr, len, libc::MADV_RANDOM) };
            Ok(MappedFile { ptr, len })
        }

        /// Drop page-table entries after a sequential validation pass. The system
        /// can fault the read-only mapping back in from its file cache.
        pub fn release_pages(&self) {
            #[cfg(target_os = "linux")]
            if self.len != 0 {
                // SAFETY: the entire mapping is live, page aligned and read-only.
                // Failure only leaves the pages resident.
                unsafe { libc::madvise(self.ptr, self.len, libc::MADV_DONTNEED) };
            }
            #[cfg(windows)]
            if self.len != 0 {
                // Unlocking pages that were never locked takes them out of the working set
                // and then reports ERROR_NOT_LOCKED.
                // SAFETY: the entire mapping is live and read-only.
                unsafe {
                    windows_sys::Win32::System::Memory::VirtualUnlock(self.ptr, self.len);
                }
            }
        }

        #[cfg(windows)]
        pub fn open(path: &Path) -> io::Result<Self> {
            use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
            use windows_sys::Win32::System::Memory::{
                CreateFileMappingW, FILE_MAP_READ, MapViewOfFile, PAGE_READONLY,
            };
            let file = std::fs::File::open(path)?;
            let len = usize::try_from(file.metadata()?.len())
                .map_err(|_| io::Error::other("檔案太大，無法映射"))?;
            if len == 0 {
                return Ok(Self {
                    ptr: std::ptr::null_mut(),
                    len,
                });
            }
            // The view keeps the mapping alive after its handle closes.
            let mapping = unsafe {
                CreateFileMappingW(
                    file.as_raw_handle(),
                    std::ptr::null(),
                    PAGE_READONLY,
                    0,
                    0,
                    std::ptr::null(),
                )
            };
            if mapping.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mapping = unsafe { OwnedHandle::from_raw_handle(mapping) };
            let ptr =
                unsafe { MapViewOfFile(mapping.as_raw_handle(), FILE_MAP_READ, 0, 0, len) }.Value;
            if ptr.is_null() {
                return Err(io::Error::last_os_error());
            }
            Ok(Self { ptr, len })
        }

        #[cfg(not(any(unix, windows)))]
        pub fn open(path: &Path) -> io::Result<Self> {
            Ok(MappedFile {
                data: std::fs::read(path)?,
            })
        }
    }

    impl AsRef<[u8]> for MappedFile {
        fn as_ref(&self) -> &[u8] {
            #[cfg(any(unix, windows))]
            {
                if self.len == 0 {
                    return &[];
                }
                unsafe { std::slice::from_raw_parts(self.ptr.cast::<u8>(), self.len) }
            }
            #[cfg(not(any(unix, windows)))]
            {
                &self.data
            }
        }
    }

    #[cfg(unix)]
    impl Drop for MappedFile {
        fn drop(&mut self) {
            if self.len > 0 {
                unsafe { libc::munmap(self.ptr, self.len) };
            }
        }
    }

    #[cfg(windows)]
    impl Drop for MappedFile {
        fn drop(&mut self) {
            use windows_sys::Win32::System::Memory::{MEMORY_MAPPED_VIEW_ADDRESS, UnmapViewOfFile};
            if self.len > 0 {
                unsafe { UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.ptr }) };
            }
        }
    }
}

pub mod transport {
    #[cfg(windows)]
    pub use super::windows::{Listener, Stream, bind, bind_exclusive, connect};

    #[cfg(unix)]
    pub use std::os::unix::net::{UnixListener as Listener, UnixStream as Stream};

    #[cfg(unix)]
    use std::io;
    #[cfg(unix)]
    use std::path::Path;

    #[cfg(unix)]
    fn refuse(msg: String) -> io::Error {
        io::Error::new(io::ErrorKind::PermissionDenied, msg)
    }

    #[cfg(unix)]
    fn check_private_dir(dir: &Path) -> io::Result<()> {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::symlink_metadata(dir)?;
        if !meta.is_dir() {
            return Err(refuse(format!("{} 不是目錄", dir.display())));
        }
        if meta.uid() != unsafe { libc::geteuid() } {
            return Err(refuse(format!("{} 不屬於目前使用者", dir.display())));
        }
        if meta.mode() & 0o077 != 0 {
            return Err(refuse(format!(
                "{} 的權限允許其他使用者存取（{:o}）",
                dir.display(),
                meta.mode() & 0o777
            )));
        }
        Ok(())
    }

    #[cfg(unix)]
    fn parent(endpoint: &Path) -> &Path {
        endpoint
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    }

    #[cfg(unix)]
    pub fn bind(endpoint: &str) -> io::Result<Listener> {
        use std::os::unix::fs::{DirBuilderExt, FileTypeExt, PermissionsExt};
        let path = Path::new(endpoint);
        let dir = parent(path);
        if !dir.exists() {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
        }
        check_private_dir(dir)?;
        match std::fs::symlink_metadata(path) {
            Ok(m) if m.file_type().is_socket() => std::fs::remove_file(path)?,
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{endpoint} 已存在且不是 socket，拒絕覆蓋"),
                ));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let listener = Listener::bind(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        Ok(listener)
    }

    /// Exclusive `flock` on `<endpoint>.lock`, held until dropped (process
    /// lifetime in the daemon). The lock file is never unlinked.
    #[cfg(unix)]
    #[derive(Debug)]
    #[allow(dead_code)] // held only for its flock
    pub struct InstanceLock(std::fs::File);

    #[cfg(unix)]
    pub fn bind_exclusive(endpoint: &str) -> io::Result<(Listener, InstanceLock)> {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        let path = Path::new(endpoint);
        let dir = parent(path);
        if !dir.exists() {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
        }
        check_private_dir(dir)?;
        let mut lock_path = path.as_os_str().to_owned();
        lock_path.push(".lock");
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(&lock_path)?;
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            let e = io::Error::last_os_error();
            return Err(if e.kind() == io::ErrorKind::WouldBlock {
                io::Error::new(
                    io::ErrorKind::AddrInUse,
                    format!("{endpoint} 已有 daemon 在執行（lock 已被持有）"),
                )
            } else {
                e
            });
        }
        let lock = InstanceLock(file);
        // Lock held: any socket still present is stale, safe to unlink.
        let listener = bind(endpoint)?;
        Ok((listener, lock))
    }

    #[cfg(unix)]
    pub fn connect(endpoint: &str) -> io::Result<Stream> {
        check_private_dir(parent(Path::new(endpoint)))?;
        Stream::connect(endpoint)
    }

    #[cfg(all(test, unix))]
    mod tests {
        use super::*;
        use std::os::unix::fs::PermissionsExt;
        use std::path::PathBuf;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct Dir(PathBuf);

        impl Dir {
            fn new() -> Self {
                static N: AtomicUsize = AtomicUsize::new(0);
                Dir(std::env::temp_dir().join(format!(
                    "ime-transport-test-{}-{}",
                    std::process::id(),
                    N.fetch_add(1, Ordering::Relaxed)
                )))
            }

            fn sock(&self) -> String {
                self.0
                    .join("run")
                    .join("d.sock")
                    .to_string_lossy()
                    .into_owned()
            }
        }

        impl Drop for Dir {
            fn drop(&mut self) {
                std::fs::remove_dir_all(&self.0).ok();
            }
        }

        fn mode(p: &Path) -> u32 {
            std::fs::metadata(p).unwrap().permissions().mode() & 0o777
        }

        #[test]
        fn bind_creates_a_private_directory_and_socket() {
            let d = Dir::new();
            let ep = d.sock();
            let _l = bind(&ep).unwrap();
            assert_eq!(mode(Path::new(&ep).parent().unwrap()), 0o700);
            assert_eq!(mode(Path::new(&ep)), 0o600);
            connect(&ep).unwrap();
        }

        #[test]
        fn second_instance_cannot_steal_while_lock_held() {
            let d = Dir::new();
            let ep = d.sock();
            let (_l, _lock) = bind_exclusive(&ep).unwrap();
            // Even a listener whose backlog is unreachable must not be unlinked.
            let err = bind_exclusive(&ep).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::AddrInUse);
            assert!(connect(&ep).is_ok());
        }

        #[test]
        fn lock_is_released_on_drop() {
            let d = Dir::new();
            let ep = d.sock();
            drop(bind_exclusive(&ep).unwrap());
            bind_exclusive(&ep).unwrap();
        }

        #[test]
        fn stale_socket_is_replaced() {
            let d = Dir::new();
            let ep = d.sock();
            drop(bind(&ep).unwrap());
            bind(&ep).unwrap();
        }

        #[test]
        fn regular_file_at_endpoint_is_not_deleted() {
            let d = Dir::new();
            let ep = d.sock();
            std::fs::DirBuilder::new()
                .recursive(true)
                .create(Path::new(&ep).parent().unwrap())
                .unwrap();
            std::fs::set_permissions(
                Path::new(&ep).parent().unwrap(),
                std::fs::Permissions::from_mode(0o700),
            )
            .unwrap();
            std::fs::write(&ep, "important").unwrap();
            assert_eq!(bind(&ep).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
            assert_eq!(std::fs::read_to_string(&ep).unwrap(), "important");
        }

        #[test]
        fn shared_directory_is_refused_for_bind_and_connect() {
            let d = Dir::new();
            let ep = d.sock();
            let dir = PathBuf::from(&ep).parent().unwrap().to_path_buf();
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
            assert_eq!(
                bind(&ep).unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
            assert_eq!(
                connect(&ep).unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
        }

        #[test]
        fn symlinked_directory_is_refused() {
            let d = Dir::new();
            let real = d.0.join("real");
            std::fs::DirBuilder::new()
                .recursive(true)
                .create(&real)
                .unwrap();
            std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o700)).unwrap();
            std::os::unix::fs::symlink(&real, d.0.join("run")).unwrap();
            assert_eq!(
                bind(&d.sock()).unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
        }
    }
}

pub const KEY_LEN: usize = 32;

pub type Key = Zeroizing<[u8; KEY_LEN]>;

/// Asks for full speed even without a window. Windows runs such processes on slow cores or at
/// low clock speeds to save power, which would delay every key.
#[cfg(windows)]
pub fn disable_power_throttling() -> io::Result<()> {
    windows::disable_power_throttling()
}

pub fn harden_process() -> io::Result<()> {
    #[cfg(unix)]
    {
        let none = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        if unsafe { libc::setrlimit(libc::RLIMIT_CORE, &none) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    #[cfg(target_os = "linux")]
    {
        if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    #[cfg(windows)]
    windows::harden_process()?;
    Ok(())
}

fn check_name(name: &str) -> io::Result<()> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if ok {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("金鑰名稱只能使用英數字、- 與 _：{name:?}"),
        ))
    }
}

fn new_key() -> io::Result<Key> {
    let mut k = Zeroizing::new([0u8; KEY_LEN]);
    getrandom::fill(k.as_mut()).map_err(|e| io::Error::other(e.to_string()))?;
    Ok(k)
}

fn to_key(bytes: Zeroizing<Vec<u8>>, origin: &str) -> io::Result<Key> {
    if bytes.len() != KEY_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "{origin} 的金鑰長度為 {} bytes，應為 {KEY_LEN}",
                bytes.len()
            ),
        ));
    }
    let mut k = Zeroizing::new([0u8; KEY_LEN]);
    k.copy_from_slice(&bytes);
    Ok(k)
}

fn secret_options() -> std::fs::OpenOptions {
    #[allow(unused_mut)]
    let mut opts = std::fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    opts
}

pub struct FileKeyStore {
    pub dir: PathBuf,
}

impl FileKeyStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        FileKeyStore { dir: dir.into() }
    }

    fn create_dir(&self) -> io::Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&self.dir)
        }
        #[cfg(not(unix))]
        std::fs::create_dir_all(&self.dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.key"))
    }

    pub fn has(&self, name: &str) -> bool {
        check_name(name).is_ok() && self.path(name).exists()
    }

    fn read(&self, path: &Path) -> io::Result<Option<Key>> {
        let mut f = match secret_options().read(true).open(path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        let mut bytes = Zeroizing::new(Vec::with_capacity(KEY_LEN + 1));
        let limit = if cfg!(windows) {
            4096
        } else {
            KEY_LEN as u64 + 1
        };
        Read::take(&mut f, limit).read_to_end(&mut bytes)?;
        #[cfg(windows)]
        let bytes = windows::protect_key(&bytes, true)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        to_key(bytes, &path.display().to_string()).map(Some)
    }

    pub fn get_or_create(&self, name: &str) -> io::Result<Key> {
        check_name(name)?;
        let path = self.path(name);
        if let Some(k) = self.read(&path)? {
            return Ok(k);
        }

        self.create_dir()?;
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = self
            .dir
            .join(format!(".{name}.{}.{seq}.tmp", std::process::id()));
        let key = new_key()?;
        {
            #[cfg(windows)]
            let protected = windows::protect_key(key.as_ref(), false)?;
            #[cfg(windows)]
            let bytes = protected.as_slice();
            #[cfg(not(windows))]
            let bytes = key.as_ref();
            let mut f = secret_options().write(true).create_new(true).open(&tmp)?;
            f.write_all(bytes)?;
            f.sync_all()?;
        }
        let linked = std::fs::hard_link(&tmp, &path);
        if linked.is_ok() {
            // Make the new directory entry durable before dropping the temp name.
            #[cfg(unix)]
            if let Err(e) = std::fs::File::open(&self.dir).and_then(|d| d.sync_all()) {
                std::fs::remove_file(&path).ok();
                std::fs::remove_file(&tmp).ok();
                return Err(e);
            }
        }
        std::fs::remove_file(&tmp)?;
        match linked {
            Ok(()) => Ok(key),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => self
                .read(&path)?
                .ok_or_else(|| io::Error::other("金鑰檔建立後消失")),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static N: AtomicUsize = AtomicUsize::new(0);
            TempDir(std::env::temp_dir().join(format!(
                "ime-platform-test-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            )))
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    #[test]
    fn mapped_files_read_back_their_bytes() {
        let dir = TempDir::new();
        std::fs::create_dir_all(&dir.0).unwrap();
        let full = dir.0.join("full");
        std::fs::write(&full, b"chengyi").unwrap();
        let mapping = mapped::MappedFile::open(&full).unwrap();
        assert_eq!(mapping.as_ref(), b"chengyi");
        mapping.release_pages();
        assert_eq!(mapping.as_ref(), b"chengyi");
        let empty = dir.0.join("empty");
        std::fs::write(&empty, b"").unwrap();
        let empty = mapped::MappedFile::open(&empty).unwrap();
        empty.release_pages();
        assert!(empty.as_ref().is_empty());
        assert!(mapped::MappedFile::open(&dir.0.join("missing")).is_err());
    }

    #[test]
    fn file_key_is_created_once_and_reused() {
        let dir = TempDir::new();
        let store = FileKeyStore::new(dir.0.join("keys"));
        let a = store.get_or_create("history").unwrap();
        let b = store.get_or_create("history").unwrap();
        assert_eq!(a, b);
        assert_ne!(*a, [0u8; KEY_LEN]);
        assert_ne!(a, store.get_or_create("other").unwrap());
    }

    #[test]
    fn has_reports_existing_keys_only() {
        let dir = TempDir::new();
        let store = FileKeyStore::new(dir.0.join("keys"));
        assert!(!store.has("history"));
        store.get_or_create("history").unwrap();
        assert!(store.has("history"));
        assert!(!store.has("other"));
        assert!(!store.has("../history"));
    }

    #[test]
    fn concurrent_creation_agrees_on_one_key() {
        let dir = TempDir::new();
        let path = dir.0.join("keys");
        let keys: Vec<Key> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..8)
                .map(|_| s.spawn(|| FileKeyStore::new(&path).get_or_create("history")))
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap().unwrap())
                .collect()
        });
        assert!(keys.windows(2).all(|w| w[0] == w[1]));
    }

    #[test]
    fn corrupted_key_file_is_an_error_not_overwritten() {
        let dir = TempDir::new();
        std::fs::create_dir_all(&dir.0).unwrap();
        let path = dir.0.join("history.key");
        std::fs::write(&path, b"short").unwrap();
        let err = FileKeyStore::new(&dir.0)
            .get_or_create("history")
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert_eq!(std::fs::read(&path).unwrap(), b"short");
    }

    #[test]
    fn key_names_cannot_escape_the_directory() {
        let dir = TempDir::new();
        let store = FileKeyStore::new(&dir.0);
        for bad in ["", "../x", "a/b", "a.key", "鍵"] {
            let err = store.get_or_create(bad).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{bad:?}");
        }
        assert!(!dir.0.exists());
    }

    #[cfg(unix)]
    #[test]
    fn key_file_and_directory_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new();
        let keys = dir.0.join("keys");
        FileKeyStore::new(&keys).get_or_create("history").unwrap();
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&keys), 0o700);
        assert_eq!(mode(&keys.join("history.key")), 0o600);
        assert_eq!(std::fs::read_dir(&keys).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn loose_key_file_permissions_are_tightened() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new();
        let store = FileKeyStore::new(&dir.0);
        let key = store.get_or_create("history").unwrap();
        let path = dir.0.join("history.key");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(store.get_or_create("history").unwrap(), key);
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_key_file_is_refused() {
        let dir = TempDir::new();
        std::fs::create_dir_all(&dir.0).unwrap();
        let target = dir.0.join("elsewhere");
        std::fs::write(&target, [1u8; KEY_LEN]).unwrap();
        std::os::unix::fs::symlink(&target, dir.0.join("history.key")).unwrap();
        assert!(FileKeyStore::new(&dir.0).get_or_create("history").is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn harden_process_disables_core_dumps() {
        harden_process().unwrap();
        let mut lim = libc::rlimit {
            rlim_cur: 1,
            rlim_max: 1,
        };
        assert_eq!(unsafe { libc::getrlimit(libc::RLIMIT_CORE, &mut lim) }, 0);
        assert_eq!(lim.rlim_cur, 0);
        assert_eq!(unsafe { libc::prctl(libc::PR_GET_DUMPABLE, 0, 0, 0, 0) }, 0);
    }
}
