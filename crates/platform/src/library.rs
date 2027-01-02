use std::ffi::{CStr, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::NonNull;
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
    LoadLibraryExW,
};
use windows::core::{PCSTR, PCWSTR, Result};

/// 불러온 DLL. 버리면 내린다
pub struct Library(HMODULE);

impl Library {
    /// `path`는 전체 경로다
    ///
    /// # Safety
    ///
    /// 불러오는 순간 그 안의 코드가 돈다. 믿을 수 있는 파일이어야 한다.
    pub unsafe fn open(path: &Path) -> Result<Self> {
        let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // 지금 폴더에서는 찾지 않는다. 엉뚱한 DLL이 끼어들 수 있다
        let places = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS;
        // SAFETY: 끝이 0인 경로다. 안의 코드는 부른 쪽이 믿는다고 약속했다
        unsafe { LoadLibraryExW(PCWSTR(path.as_ptr()), None, places) }.map(Self)
    }

    /// 내보낸 이름의 주소. 이 `Library`가 사는 동안만 쓸 수 있다
    pub fn symbol(&self, name: &CStr) -> Option<NonNull<c_void>> {
        // SAFETY: 불러 둔 모듈과 끝이 0인 이름이다
        let found = unsafe { GetProcAddress(self.0, PCSTR(name.as_ptr().cast())) }?;
        NonNull::new(found as *mut c_void)
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: 이 모듈의 주인은 `self` 하나다
        let _ = unsafe { FreeLibrary(self.0) };
    }
}
