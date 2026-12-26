use crate::imaging::{self, Result};
use image::RgbaImage;

#[derive(Clone)]
pub struct Window {
    pub title: String,
    #[cfg(windows)]
    handle: isize,
    #[cfg(windows)]
    process: u32,
}

#[derive(Clone)]
pub enum Capture {
    Region,
    Display,
    Window(#[cfg_attr(target_os = "macos", allow(dead_code))] Window),
}

#[cfg(target_os = "macos")]
pub use mac::{capture, copy, paste, preflight, request_permission, windows};

#[cfg(windows)]
mod win {
    use super::*;
    use std::{
        ffi::c_void,
        mem::size_of,
        ptr::{null, null_mut},
    };
    use windows_sys::Win32::{
        Foundation::{GlobalFree, HWND, LPARAM, RECT},
        Graphics::Gdi::*,
        Storage::Xps::PrintWindow,
        System::{DataExchange::*, Memory::*},
        UI::WindowsAndMessaging::*,
    };

    struct ScreenDc(HWND, HDC);
    impl Drop for ScreenDc {
        fn drop(&mut self) {
            unsafe {
                ReleaseDC(self.0, self.1);
            }
        }
    }
    struct MemoryDc(HDC);
    impl Drop for MemoryDc {
        fn drop(&mut self) {
            unsafe {
                DeleteDC(self.0);
            }
        }
    }
    struct Bitmap(HBITMAP);
    impl Drop for Bitmap {
        fn drop(&mut self) {
            unsafe {
                DeleteObject(self.0);
            }
        }
    }

    unsafe extern "system" fn collect(hwnd: HWND, param: LPARAM) -> i32 {
        let windows = unsafe { &mut *(param as *mut Vec<Window>) };
        if windows.len() >= 200 {
            return 0;
        }
        let mut process = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut process);
            if process == std::process::id() || IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
                return 1;
            }
            let mut title = [0_u16; 512];
            let size = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
            if size > 0 {
                let title = String::from_utf16_lossy(&title[..size as usize]);
                let title: String = title
                    .chars()
                    .filter(|character| !character.is_control())
                    .collect();
                if !title.trim().is_empty() {
                    windows.push(Window {
                        title,
                        handle: hwnd as isize,
                        process,
                    });
                }
            }
        }
        1
    }

    pub fn windows() -> Vec<Window> {
        let mut windows = Vec::new();
        unsafe {
            EnumWindows(Some(collect), (&mut windows as *mut Vec<Window>) as LPARAM);
        }
        windows
    }

    pub fn capture(mode: &Capture) -> Result<RgbaImage> {
        let desktop = null_mut();
        let (x, y, width, height, window) = unsafe {
            match mode {
                Capture::Region => (
                    GetSystemMetrics(SM_XVIRTUALSCREEN),
                    GetSystemMetrics(SM_YVIRTUALSCREEN),
                    GetSystemMetrics(SM_CXVIRTUALSCREEN),
                    GetSystemMetrics(SM_CYVIRTUALSCREEN),
                    None,
                ),
                Capture::Display => (
                    0,
                    0,
                    GetSystemMetrics(SM_CXSCREEN),
                    GetSystemMetrics(SM_CYSCREEN),
                    None,
                ),
                Capture::Window(target) => {
                    let hwnd = target.handle as HWND;
                    let mut rectangle = RECT::default();
                    let mut process = 0;
                    GetWindowThreadProcessId(hwnd, &mut process);
                    if process != target.process
                        || IsWindowVisible(hwnd) == 0
                        || IsIconic(hwnd) != 0
                        || GetWindowRect(hwnd, &mut rectangle) == 0
                    {
                        return Err("The selected window is no longer available.".into());
                    }
                    (
                        0,
                        0,
                        rectangle.right.saturating_sub(rectangle.left),
                        rectangle.bottom.saturating_sub(rectangle.top),
                        Some(hwnd),
                    )
                }
            }
        };
        let size = (width.max(0) as u32, height.max(0) as u32);
        imaging::check_size(size.0, size.1)?;
        // The bitmap owns the writable DIB memory. Restore the original selection before dropping it.
        unsafe {
            let screen = ScreenDc(desktop, GetDC(desktop));
            if screen.1.is_null() {
                return Err("Could not open the current display.".into());
            }
            let memory = MemoryDc(CreateCompatibleDC(screen.1));
            if memory.0.is_null() {
                return Err("Could not allocate a capture context.".into());
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut pixels: *mut c_void = null_mut();
            let bitmap = Bitmap(CreateDIBSection(
                memory.0,
                &info,
                DIB_RGB_COLORS,
                &mut pixels,
                null_mut(),
                0,
            ));
            if bitmap.0.is_null() || pixels.is_null() {
                return Err("Could not allocate capture pixels.".into());
            }
            let original = SelectObject(memory.0, bitmap.0);
            if original.is_null() || original as isize == -1 {
                return Err("Could not select the capture bitmap.".into());
            }
            let result = match window {
                Some(hwnd) => PrintWindow(hwnd, memory.0, 2),
                None => BitBlt(
                    memory.0,
                    0,
                    0,
                    width,
                    height,
                    screen.1,
                    x,
                    y,
                    SRCCOPY | CAPTUREBLT,
                ),
            };
            GdiFlush();
            SelectObject(memory.0, original);
            if result == 0 {
                return Err(
                    "Windows could not capture that surface. Protected content may be unavailable."
                        .into(),
                );
            }
            let bytes = std::slice::from_raw_parts(
                pixels.cast::<u8>(),
                size.0 as usize * size.1 as usize * 4,
            );
            let mut rgba = Vec::with_capacity(bytes.len());
            for pixel in bytes.chunks_exact(4) {
                rgba.extend_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
            }
            RgbaImage::from_raw(size.0, size.1, rgba)
                .ok_or_else(|| "Invalid capture buffer.".into())
        }
    }

    struct Clipboard(HWND);
    impl Clipboard {
        fn open() -> Result<Self> {
            // SetClipboardData needs an owner after EmptyClipboard. STATIC is a built-in class.
            let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
            unsafe {
                let owner = CreateWindowExW(
                    0,
                    class.as_ptr(),
                    null(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    null_mut(),
                    null_mut(),
                    null(),
                );
                if owner.is_null() {
                    return Err("Could not create a clipboard owner.".into());
                }
                if OpenClipboard(owner) == 0 {
                    DestroyWindow(owner);
                    return Err("The clipboard is busy. Try again.".into());
                }
                Ok(Self(owner))
            }
        }
        fn png_format() -> u32 {
            let name: Vec<u16> = "PNG\0".encode_utf16().collect();
            unsafe { RegisterClipboardFormatW(name.as_ptr()) }
        }
        fn read(
            &self,
            format: u32,
            decode: impl FnOnce(&[u8]) -> Result<RgbaImage>,
        ) -> Result<RgbaImage> {
            if format == 0 {
                return Err("This clipboard format is unavailable.".into());
            }
            unsafe {
                let data = GetClipboardData(format);
                if data.is_null() {
                    return Err("No image in the clipboard.".into());
                }
                let size = GlobalSize(data);
                if size == 0 || size as u64 > imaging::MAX_BYTES {
                    return Err("Clipboard image exceeds the size limit.".into());
                }
                let source = GlobalLock(data);
                if source.is_null() {
                    return Err("Could not read the clipboard image.".into());
                }
                struct Locked(*mut c_void);
                impl Drop for Locked {
                    fn drop(&mut self) {
                        unsafe {
                            GlobalUnlock(self.0);
                        }
                    }
                }
                let _lock = Locked(data);
                decode(std::slice::from_raw_parts(source.cast::<u8>(), size))
            }
        }
        fn write(&self, format: u32, bytes: &[u8]) -> Result<()> {
            if format == 0 {
                return Err("The clipboard format is unavailable.".into());
            }
            unsafe {
                let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
                if memory.is_null() {
                    return Err("Could not allocate clipboard memory.".into());
                }
                let destination = GlobalLock(memory);
                if destination.is_null() {
                    GlobalFree(memory);
                    return Err("Could not write clipboard memory.".into());
                }
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), destination.cast(), bytes.len());
                GlobalUnlock(memory);
                if SetClipboardData(format, memory).is_null() {
                    GlobalFree(memory);
                    return Err("Windows could not accept the image on the clipboard.".into());
                }
            }
            Ok(())
        }
    }
    impl Drop for Clipboard {
        fn drop(&mut self) {
            unsafe {
                CloseClipboard();
                DestroyWindow(self.0);
            }
        }
    }

    fn decode_dib(bytes: &[u8]) -> Result<RgbaImage> {
        let mut decoder =
            image::codecs::bmp::BmpDecoder::new_without_file_header(std::io::Cursor::new(bytes))
                .map_err(imaging::message)?;
        use image::ImageDecoder;
        let (width, height) = decoder.dimensions();
        imaging::check_size(width, height)?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(imaging::MAX_EDGE);
        limits.max_image_height = Some(imaging::MAX_EDGE);
        limits.max_alloc = Some(256 * 1024 * 1024);
        decoder.set_limits(limits).map_err(imaging::message)?;
        Ok(image::DynamicImage::from_decoder(decoder)
            .map_err(imaging::message)?
            .into_rgba8())
    }

    pub fn paste() -> Result<RgbaImage> {
        let clipboard = Clipboard::open()?;
        clipboard
            .read(Clipboard::png_format(), imaging::from_bytes)
            .or_else(|_| clipboard.read(17, decode_dib)) // CF_DIBV5
            .or_else(|_| clipboard.read(8, decode_dib)) // CF_DIB
    }

    pub fn copy(image: &RgbaImage) -> Result<()> {
        let bytes = imaging::png(image)?;
        let mut dib = Vec::with_capacity(40 + image.as_raw().len());
        dib.extend_from_slice(&40_u32.to_le_bytes());
        dib.extend_from_slice(&(image.width() as i32).to_le_bytes());
        dib.extend_from_slice(&(-(image.height() as i32)).to_le_bytes());
        dib.extend_from_slice(&1_u16.to_le_bytes());
        dib.extend_from_slice(&32_u16.to_le_bytes());
        dib.resize(40, 0);
        for pixel in image.pixels() {
            dib.extend_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
        }
        let clipboard = Clipboard::open()?;
        if unsafe { EmptyClipboard() } == 0 {
            return Err("Windows could not clear the clipboard.".into());
        }
        clipboard.write(Clipboard::png_format(), &bytes)?;
        let _ = clipboard.write(8, &dib);
        Ok(())
    }
}

#[cfg(windows)]
pub use win::{capture, copy, paste, windows};

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
    use std::{ffi::c_void, process::Command};

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGPreflightScreenCaptureAccess() -> bool;
        fn CGRequestScreenCaptureAccess() -> bool;
    }
    pub fn preflight() -> bool {
        unsafe { CGPreflightScreenCaptureAccess() }
    }
    pub fn request_permission(first: bool) {
        if first {
            unsafe {
                CGRequestScreenCaptureAccess();
            }
        } else {
            let _ = Command::new("/usr/bin/open")
                .arg(
                    "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture",
                )
                .spawn();
        }
    }

    pub fn windows() -> Vec<Window> {
        vec![Window {
            title: "Choose a window on screen".into(),
        }]
    }

    pub fn capture(mode: &Capture) -> Result<RgbaImage> {
        let directory = tempfile::Builder::new()
            .prefix("Stillshot-")
            .tempdir()
            .map_err(imaging::message)?;
        let path = directory.path().join("Capture.png");
        let flags: &[&str] = match mode {
            Capture::Region => &["-i", "-s"],
            Capture::Window(_) => &["-i", "-w"],
            Capture::Display => &["-m"],
        };
        let status = Command::new("/usr/sbin/screencapture")
            .args(["-x", "-t", "png"])
            .args(flags)
            .arg(&path)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map_err(imaging::message)?;
        if !status.success() || !path.exists() {
            return Err(if matches!(mode, Capture::Display) {
                "macOS did not capture the display."
            } else {
                "Capture cancelled."
            }
            .into());
        }
        imaging::open(&path)
    }

    pub fn paste() -> Result<RgbaImage> {
        // Called on the UI thread. Retain NSData while borrowing its byte buffer.
        unsafe {
            let clipboard: Retained<AnyObject> = msg_send![class!(NSPasteboard), generalPasteboard];
            for flavor in [c"public.png", c"public.tiff", c"public.jpeg"] {
                let kind: Retained<AnyObject> =
                    msg_send![class!(NSString), stringWithUTF8String: flavor.as_ptr()];
                let data: Option<Retained<AnyObject>> = msg_send![&*clipboard, dataForType: &*kind];
                if let Some(data) = data {
                    let length: usize = msg_send![&*data, length];
                    if length as u64 > imaging::MAX_BYTES {
                        return Err("The clipboard image exceeds 128 MiB.".into());
                    }
                    let bytes: *const u8 = msg_send![&*data, bytes];
                    if length > 0 && !bytes.is_null() {
                        return imaging::from_bytes(std::slice::from_raw_parts(bytes, length));
                    }
                }
            }
        }
        Err("No supported image in the clipboard.".into())
    }

    pub fn copy(image: &RgbaImage) -> Result<()> {
        let bytes = imaging::png(image)?;
        unsafe {
            let clipboard: Retained<AnyObject> = msg_send![class!(NSPasteboard), generalPasteboard];
            let format: Retained<AnyObject> =
                msg_send![class!(NSString), stringWithUTF8String: c"public.png".as_ptr()];
            let data: Retained<AnyObject> = msg_send![class!(NSData), dataWithBytes: bytes.as_ptr().cast::<c_void>(), length: bytes.len()];
            let _: isize = msg_send![&*clipboard, clearContents];
            let written: bool = msg_send![&*clipboard, setData: &*data, forType: &*format];
            if !written {
                return Err("macOS could not write the image to the clipboard.".into());
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
pub struct Session(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(windows)]
pub fn single_instance() -> Result<Session> {
    use windows_sys::Win32::{
        Foundation::{GetLastError, ERROR_ALREADY_EXISTS},
        System::Threading::CreateMutexW,
    };
    let name: Vec<u16> = "Local\\org.stillshot.ScreenshotEditor.session\0"
        .encode_utf16()
        .collect();
    unsafe {
        let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if handle.is_null() {
            return Err("Could not create the Stillshot session.".into());
        }
        let session = Session(handle);
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Err(
                "Stillshot is already running. Quit it before installing or removing files.".into(),
            );
        }
        Ok(session)
    }
}
