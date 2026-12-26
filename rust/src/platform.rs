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
            let byte_count = size.0 as usize * size.1 as usize * 4;
            let result = match window {
                Some(hwnd) => {
                    // Ask the window to render itself first. The compositor mode can
                    // supply the rendering for windows that paint blank with WM_PRINT.
                    let classic = PrintWindow(hwnd, memory.0, 0);
                    GdiFlush();
                    let blank = std::slice::from_raw_parts(pixels.cast::<u8>(), byte_count)
                        .chunks_exact(4)
                        .all(|pixel| pixel[..3] == [0, 0, 0]);
                    if classic == 0 || blank {
                        let composited = PrintWindow(hwnd, memory.0, 2);
                        GdiFlush();
                        if composited == 0 && classic != 0 {
                            // The first call succeeded with a legitimate black image.
                            std::ptr::write_bytes(pixels.cast::<u8>(), 0, byte_count);
                        }
                        classic | composited
                    } else {
                        classic
                    }
                }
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
            let bytes = std::slice::from_raw_parts(pixels.cast::<u8>(), byte_count);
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

    fn dib(image: &RgbaImage) -> Vec<u8> {
        let mut dib = Vec::with_capacity(40 + image.as_raw().len());
        dib.extend_from_slice(&40_u32.to_le_bytes());
        dib.extend_from_slice(&(image.width() as i32).to_le_bytes());
        dib.extend_from_slice(&(-(image.height() as i32)).to_le_bytes());
        dib.extend_from_slice(&1_u16.to_le_bytes());
        dib.extend_from_slice(&32_u16.to_le_bytes());
        dib.resize(40, 0);
        for pixel in image.pixels().copied() {
            let [red, green, blue] = imaging::over_white(pixel);
            dib.extend_from_slice(&[blue, green, red, 255]);
        }
        dib
    }

    pub fn copy(image: &RgbaImage) -> Result<()> {
        let bytes = imaging::png(image)?;
        let dib = dib(image);
        let clipboard = Clipboard::open()?;
        if unsafe { EmptyClipboard() } == 0 {
            return Err("Windows could not clear the clipboard.".into());
        }
        clipboard.write(Clipboard::png_format(), &bytes)?;
        let _ = clipboard.write(8, &dib);
        Ok(())
    }
    #[cfg(test)]
    mod windows_live {
        use super::*;
        use std::{sync::mpsc, thread, time::Duration};

        const CAPTURE_COLOR: u32 = 0x003b8ee9;
        static CLASS: &[u16] = &[
            83, 116, 105, 108, 108, 115, 104, 111, 116, 70, 105, 120, 116, 117, 114, 101, 0,
        ];

        unsafe fn paint(hwnd: HWND, dc: HDC) {
            unsafe {
                let mut rect = RECT::default();
                if GetClientRect(hwnd, &mut rect) != 0 {
                    let brush = CreateSolidBrush(CAPTURE_COLOR);
                    FillRect(dc, &rect, brush);
                    DeleteObject(brush);
                }
            }
        }

        unsafe extern "system" fn window_proc(
            hwnd: HWND,
            message: u32,
            wparam: usize,
            lparam: isize,
        ) -> isize {
            unsafe {
                match message {
                    WM_PAINT => {
                        let mut ps = PAINTSTRUCT::default();
                        let dc = BeginPaint(hwnd, &mut ps);
                        paint(hwnd, dc);
                        EndPaint(hwnd, &ps);
                        0
                    }
                    WM_PRINT | WM_PRINTCLIENT => {
                        paint(hwnd, wparam as HDC);
                        0
                    }
                    WM_DESTROY => {
                        PostQuitMessage(0);
                        0
                    }
                    _ => DefWindowProcW(hwnd, message, wparam, lparam),
                }
            }
        }

        struct Fixture {
            hwnd: isize,
            join: Option<thread::JoinHandle<()>>,
        }

        impl Fixture {
            fn show() -> Self {
                let (send, receive) = mpsc::channel();
                let join = thread::spawn(move || unsafe {
                    let instance =
                        windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(null());
                    let registration = WNDCLASSW {
                        hInstance: instance,
                        lpszClassName: CLASS.as_ptr(),
                        lpfnWndProc: Some(window_proc),
                        ..Default::default()
                    };
                    if RegisterClassW(&registration) == 0 {
                        let _ = send.send(0);
                        return;
                    }
                    let hwnd = CreateWindowExW(
                        WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                        CLASS.as_ptr(),
                        CLASS.as_ptr(),
                        WS_POPUP,
                        42,
                        42,
                        272,
                        162,
                        null_mut(),
                        null_mut(),
                        instance,
                        null(),
                    );
                    if hwnd.is_null() {
                        let _ = send.send(0);
                        return;
                    }
                    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                    UpdateWindow(hwnd);
                    let _ = send.send(hwnd as isize);
                    let mut message = MSG::default();
                    while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                        TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                    UnregisterClassW(CLASS.as_ptr(), instance);
                });
                let hwnd = receive
                    .recv_timeout(Duration::from_secs(10))
                    .expect("fixture launch");
                assert_ne!(hwnd, 0, "could not create the Win32 window fixture");
                Self {
                    hwnd,
                    join: Some(join),
                }
            }
        }

        impl Drop for Fixture {
            fn drop(&mut self) {
                unsafe {
                    PostMessageW(self.hwnd as HWND, WM_CLOSE, 0, 0);
                }
                if let Some(join) = self.join.take() {
                    join.join().expect("fixture shutdown");
                }
            }
        }

        #[test]
        #[ignore = "requires an interactive Windows desktop; contains only a synthetic fixture"]
        fn captures_display_region_and_window() {
            let fixture = Fixture::show();
            let color = image::Rgba([0xe9, 0x8e, 0x3b, 255]);
            let selected = Window {
                title: String::from("Stillshot fixture"),
                handle: fixture.hwnd,
                process: std::process::id(),
            };
            let window = capture(&Capture::Window(selected)).expect("PrintWindow capture");
            assert_eq!(window.dimensions(), (272, 162));
            assert_eq!(
                *window.get_pixel(120, 70),
                color,
                "PrintWindow fixture pixel"
            );

            let mut captured = None;
            for _ in 0..15 {
                let display = capture(&Capture::Display).expect("primary monitor BitBlt");
                if display.get_pixel_checked(150, 100) == Some(&color) {
                    captured = Some(display);
                    break;
                }
                thread::sleep(Duration::from_millis(120));
            }
            let display = captured
                .expect("the interactive display did not show the synthetic foreground fixture");
            let region = capture(&Capture::Region).expect("virtual monitor BitBlt");
            let (x, y) = unsafe {
                (
                    GetSystemMetrics(SM_XVIRTUALSCREEN),
                    GetSystemMetrics(SM_YVIRTUALSCREEN),
                )
            };
            let (left, top) = (
                u32::try_from(142 - x).unwrap(),
                u32::try_from(92 - y).unwrap(),
            );
            let cropped = crate::editor::crop(&region, (left, top), (left + 16, top + 16))
                .expect("capture region crop");
            assert!(cropped.pixels().all(|pixel| *pixel == color));
            assert!(display.width() <= region.width());
            assert!(display.height() <= region.height());
            println!(
                "Native PrintWindow, primary display BitBlt, and virtual display region passed."
            );
        }

        #[test]
        #[ignore = "modifies the clipboard; run only in a disposable Windows session"]
        fn copies_png_and_pastes_png_and_native_dib() {
            let expected = RgbaImage::from_fn(11, 7, |x, y| {
                image::Rgba([x as u8 * 17, y as u8 * 24, 151, 77])
            });
            copy(&expected).expect("publish PNG and DIB formats to the native clipboard");
            assert_eq!(paste().expect("paste clipboard PNG"), expected);
            let opaque = RgbaImage::from_fn(11, 7, |x, y| {
                let source = expected.get_pixel(x, y);
                let rgb = [source[0], source[1], source[2]]
                    .map(|value| ((u16::from(value) * 77 + 255 * 178) / 255) as u8);
                image::Rgba([rgb[0], rgb[1], rgb[2], 255])
            });
            {
                let clipboard = Clipboard::open().expect("open native clipboard");
                assert_eq!(
                    clipboard.read(8, decode_dib).expect("read companion DIB"),
                    opaque
                );
                assert_ne!(unsafe { EmptyClipboard() }, 0);
                clipboard
                    .write(8, &dib(&opaque))
                    .expect("publish only native DIB");
            }
            assert_eq!(paste().expect("paste native DIB fallback"), opaque);
            println!("Native clipboard PNG, RGB DIB, and DIB-only paste passed.");
        }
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
