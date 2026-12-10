mod flowseal;
pub(crate) mod updates;
pub mod warp;
pub mod wiresock;

pub use flowseal::FlowsealProvider;
pub(crate) use flowseal::YOUTUBE_WS_SETTINGS_FILE;

#[cfg(windows)]
fn file_version(path: &std::path::Path) -> Option<String> {
    use std::{mem::size_of, os::windows::ffi::OsStrExt, ptr};
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO,
    };

    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut handle = 0;
    // The UTF-16 filename is terminated. Version queries use the buffers sized by Windows.
    unsafe {
        let size = GetFileVersionInfoSizeW(path.as_ptr(), &mut handle);
        if size == 0 {
            return None;
        }
        let mut version = vec![0u8; size as usize];
        if GetFileVersionInfoW(path.as_ptr(), 0, size, version.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let root = [b'\\' as u16, 0];
        let mut value = ptr::null_mut();
        let mut length = 0;
        if VerQueryValueW(
            version.as_ptr().cast(),
            root.as_ptr(),
            &mut value,
            &mut length,
        ) == 0
            || value.is_null()
            || (length as usize) < size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }
        let info = value.cast::<VS_FIXEDFILEINFO>().read_unaligned();
        (info.dwSignature == 0xfeef04bd).then(|| {
            format!(
                "{}.{}.{}.{}",
                info.dwFileVersionMS >> 16,
                info.dwFileVersionMS & 0xffff,
                info.dwFileVersionLS >> 16,
                info.dwFileVersionLS & 0xffff
            )
        })
    }
}

#[cfg(not(windows))]
fn file_version(_path: &std::path::Path) -> Option<String> {
    None
}
