//! MinGW 目标的 WebView2Loader 运行期加载。
//!
//! `webview2-com-sys` 在非 MSVC 目标上把 `WebView2Loader.dll` 写成加载期导入；程序旁没有这个 DLL 时，
//! 进程在进入 `main` 之前就报“找不到 WebView2Loader.dll”。这里给出同名导出，第一次调用时把外壳随程序
//! 携带的 DLL 写到用户本地目录再 `LoadLibraryW`，转发给真正的加载器。MSVC 目标静态链接加载器，不需要这层。

#![allow(clippy::missing_safety_doc)]

#[cfg(not(all(target_os = "windows", target_env = "gnu")))]
pub fn provide(_loader_dll: &'static [u8]) {}

#[cfg(all(target_os = "windows", target_env = "gnu"))]
mod gnu {
    use std::ffi::c_void;
    use std::fs;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::sync::OnceLock;

    const DLL_NAME: &str = "WebView2Loader.dll";
    const E_FAIL: i32 = 0x8000_4005_u32 as i32;

    static EMBEDDED: OnceLock<&'static [u8]> = OnceLock::new();
    static LOADER: OnceLock<Option<Loader>> = OnceLock::new();

    pub fn provide(loader_dll: &'static [u8]) {
        let _ = EMBEDDED.set(loader_dll);
    }

    type CompareVersionsFn = unsafe extern "system" fn(*const u16, *const u16, *mut i32) -> i32;
    type CreateEnvironmentFn = unsafe extern "system" fn(*mut c_void) -> i32;
    type CreateEnvironmentWithOptionsFn =
        unsafe extern "system" fn(*const u16, *const u16, *mut c_void, *mut c_void) -> i32;
    type BrowserVersionFn = unsafe extern "system" fn(*const u16, *mut *mut u16) -> i32;
    type BrowserVersionWithOptionsFn =
        unsafe extern "system" fn(*const u16, *mut c_void, *mut *mut u16) -> i32;

    struct Loader {
        compare_versions: CompareVersionsFn,
        create_environment: CreateEnvironmentFn,
        create_environment_with_options: CreateEnvironmentWithOptionsFn,
        browser_version: BrowserVersionFn,
        browser_version_with_options: BrowserVersionWithOptionsFn,
    }

    fn loader() -> Option<&'static Loader> {
        LOADER.get_or_init(load).as_ref()
    }

    fn load() -> Option<Loader> {
        let module = load_module()?;
        unsafe {
            Some(Loader {
                compare_versions: symbol(module, b"CompareBrowserVersions\0")?,
                create_environment: symbol(module, b"CreateCoreWebView2Environment\0")?,
                create_environment_with_options: symbol(
                    module,
                    b"CreateCoreWebView2EnvironmentWithOptions\0",
                )?,
                browser_version: symbol(module, b"GetAvailableCoreWebView2BrowserVersionString\0")?,
                browser_version_with_options: symbol(
                    module,
                    b"GetAvailableCoreWebView2BrowserVersionStringWithOptions\0",
                )?,
            })
        }
    }

    /// 先加载随程序携带的副本；写盘或加载失败时退回程序旁的 DLL。
    fn load_module() -> Option<*mut c_void> {
        if let Some(bytes) = EMBEDDED.get()
            && let Some(path) = write_embedded(bytes)
        {
            let module = load_library(&path);
            if !module.is_null() {
                return Some(module);
            }
        }
        let sibling = std::env::current_exe().ok()?.with_file_name(DLL_NAME);
        if sibling.is_file() {
            let module = load_library(&sibling);
            if !module.is_null() {
                return Some(module);
            }
        }
        None
    }

    fn write_embedded(bytes: &[u8]) -> Option<PathBuf> {
        let dir = extract_dir();
        fs::create_dir_all(&dir).ok()?;
        let path = dir.join(DLL_NAME);
        if fs::read(&path).is_ok_and(|existing| existing == bytes) {
            return Some(path);
        }
        let temp = dir.join(format!("{DLL_NAME}.{}.tmp", std::process::id()));
        if fs::write(&temp, bytes).is_err() {
            let _ = fs::remove_file(&temp);
            return None;
        }
        if fs::rename(&temp, &path).is_err() {
            let _ = fs::remove_file(&temp);
            if !fs::read(&path).is_ok_and(|existing| existing == bytes) {
                return None;
            }
        }
        Some(path)
    }

    fn extract_dir() -> PathBuf {
        match std::env::var_os("LOCALAPPDATA") {
            Some(dir) if !dir.is_empty() => PathBuf::from(dir).join("io.sopstudio.desktop"),
            _ => std::env::temp_dir().join("io.sopstudio.desktop"),
        }
    }

    fn load_library(path: &Path) -> *mut c_void {
        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe { LoadLibraryW(wide.as_ptr()) }
    }

    unsafe fn symbol<T: Copy>(module: *mut c_void, name: &'static [u8]) -> Option<T> {
        let raw = unsafe { GetProcAddress(module, name.as_ptr()) };
        if raw.is_null() {
            return None;
        }
        Some(unsafe { std::mem::transmute_copy(&raw) })
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn CompareBrowserVersions(
        version1: *const u16,
        version2: *const u16,
        result: *mut i32,
    ) -> i32 {
        match loader() {
            Some(loader) => unsafe { (loader.compare_versions)(version1, version2, result) },
            None => E_FAIL,
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn CreateCoreWebView2Environment(
        environment_created_handler: *mut c_void,
    ) -> i32 {
        match loader() {
            Some(loader) => unsafe { (loader.create_environment)(environment_created_handler) },
            None => E_FAIL,
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn CreateCoreWebView2EnvironmentWithOptions(
        browser_executable_folder: *const u16,
        user_data_folder: *const u16,
        environment_options: *mut c_void,
        environment_created_handler: *mut c_void,
    ) -> i32 {
        match loader() {
            Some(loader) => unsafe {
                (loader.create_environment_with_options)(
                    browser_executable_folder,
                    user_data_folder,
                    environment_options,
                    environment_created_handler,
                )
            },
            None => E_FAIL,
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn GetAvailableCoreWebView2BrowserVersionString(
        browser_executable_folder: *const u16,
        version_info: *mut *mut u16,
    ) -> i32 {
        match loader() {
            Some(loader) => unsafe {
                (loader.browser_version)(browser_executable_folder, version_info)
            },
            None => E_FAIL,
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn GetAvailableCoreWebView2BrowserVersionStringWithOptions(
        browser_executable_folder: *const u16,
        environment_options: *mut c_void,
        version_info: *mut *mut u16,
    ) -> i32 {
        match loader() {
            Some(loader) => unsafe {
                (loader.browser_version_with_options)(
                    browser_executable_folder,
                    environment_options,
                    version_info,
                )
            },
            None => E_FAIL,
        }
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryW(file_name: *const u16) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
    }
}

#[cfg(all(target_os = "windows", target_env = "gnu"))]
pub use gnu::provide;
