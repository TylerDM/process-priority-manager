//! Program icons for the list.
//!
//! A rule names only an executable, such as `cargo.exe`, so its file is looked
//! for where Windows itself would find it: a running copy, the App Paths
//! registration, then the search path. The shell draws the icon, which covers
//! packaged apps too, and it is encoded as a PNG for the window to show.

use std::collections::HashMap;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{CloseHandle, HANDLE, SIZE};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits,
    GetObjectW, HBITMAP, HGDIOBJ, ReleaseDC,
};
use windows::Win32::Storage::FileSystem::SearchPathW;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_ICONONLY,
};
use windows::core::{HSTRING, PWSTR};
use windows_registry::{CURRENT_USER, LOCAL_MACHINE};

/// Pixels. The list shows icons at 24 DIPs, so this stays sharp at 200% scale.
const ICON_SIZE: i32 = 48;

const APP_PATHS: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths";

/// PNG icons for `images`, keyed by lowercase name. A program whose file
/// can't be found, or that the shell has no icon for, is left out.
///
/// Blocking: call it from a background task. The shell needs a
/// single-threaded apartment, so the work runs on a thread of its own.
pub fn load(images: Vec<String>) -> HashMap<String, Vec<u8>> {
    std::thread::spawn(move || {
        // SAFETY: paired with CoUninitialize on this thread, which ends here.
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let running = running_programs();
        let icons = images
            .into_iter()
            .filter_map(|image| {
                let key = image.to_lowercase();
                let path = running.get(&key).cloned().or_else(|| find(&image))?;
                Some((key, icon_png(&path)?))
            })
            .collect();
        if com.is_ok() {
            unsafe { CoUninitialize() };
        }
        icons
    })
    .join()
    .unwrap_or_default()
}

/// Where `image` is installed, from App Paths or the search path.
fn find(image: &str) -> Option<PathBuf> {
    for root in [CURRENT_USER, LOCAL_MACHINE] {
        if let Ok(path) = root
            .open(format!(r"{APP_PATHS}\{image}"))
            .and_then(|key| key.get_string(""))
        {
            let path = PathBuf::from(path.trim().trim_matches('"'));
            if path.is_file() {
                return Some(path);
            }
        }
    }
    let mut buffer = [0u16; 1024];
    // SAFETY: the buffer outlives the call, which writes at most its length.
    let len = unsafe { SearchPathW(None, &HSTRING::from(image), None, Some(&mut buffer), None) };
    let len = len as usize;
    (len > 0 && len < buffer.len()).then(|| PathBuf::from(OsString::from_wide(&buffer[..len])))
}

/// The full path of every running program this user can see, by lowercase
/// file name.
fn running_programs() -> HashMap<String, PathBuf> {
    let mut programs = HashMap::new();
    // SAFETY: the snapshot handle is closed below; the entry is sized as the
    // API requires.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return programs;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut next = Process32FirstW(snapshot, &mut entry);
        while next.is_ok() {
            let name = wide_str(&entry.szExeFile).to_lowercase();
            if !programs.contains_key(&name)
                && let Some(path) = process_path(entry.th32ProcessID)
            {
                programs.insert(name, path);
            }
            next = Process32NextW(snapshot, &mut entry);
        }
        _ = CloseHandle(snapshot);
    }
    programs
}

fn process_path(pid: u32) -> Option<PathBuf> {
    // SAFETY: the handle is closed before returning; the buffer outlives the
    // call and its length is passed in.
    unsafe {
        let process: HANDLE = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        );
        _ = CloseHandle(process);
        result.ok()?;
        Some(PathBuf::from(OsString::from_wide(&buffer[..len as usize])))
    }
}

fn wide_str(buffer: &[u16]) -> String {
    let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..len])
}

/// The shell's icon for `path`, as a PNG.
fn icon_png(path: &Path) -> Option<Vec<u8>> {
    // SAFETY: COM is initialized on this thread by `load`; the bitmap is
    // deleted once its pixels are copied.
    unsafe {
        let item: IShellItemImageFactory =
            SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None).ok()?;
        let bitmap = item
            .GetImage(
                SIZE {
                    cx: ICON_SIZE,
                    cy: ICON_SIZE,
                },
                SIIGBF_ICONONLY,
            )
            .ok()?;
        let pixels = bitmap_rgba(bitmap);
        _ = DeleteObject(HGDIOBJ(bitmap.0));
        let (width, height, rgba) = pixels?;
        Some(encode_png(width, height, &rgba))
    }
}

/// The bitmap's pixels as straight-alpha RGBA rows, top to bottom.
unsafe fn bitmap_rgba(bitmap: HBITMAP) -> Option<(u32, u32, Vec<u8>)> {
    let mut info = BITMAP::default();
    // SAFETY: `info` is a BITMAP and its size is passed in.
    let read = unsafe {
        GetObjectW(
            HGDIOBJ(bitmap.0),
            size_of::<BITMAP>() as i32,
            Some((&raw mut info).cast()),
        )
    };
    if read == 0 || info.bmWidth <= 0 || info.bmHeight <= 0 {
        return None;
    }
    let (width, height) = (info.bmWidth, info.bmHeight);
    let mut header = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height, // top-down rows
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bgra = vec![0u8; width as usize * height as usize * 4];
    // SAFETY: `bgra` holds exactly `height` rows of 32-bit pixels, as the
    // header describes; the screen DC is released after use.
    let lines = unsafe {
        let dc = GetDC(None);
        let lines = GetDIBits(
            dc,
            bitmap,
            0,
            height as u32,
            Some(bgra.as_mut_ptr().cast()),
            &mut header,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, dc);
        lines
    };
    if lines != height {
        return None;
    }
    Some((width as u32, height as u32, to_rgba(bgra)))
}

/// Turns the shell's BGRA pixels into straight-alpha RGBA. The shell hands
/// back premultiplied alpha; if a colour channel exceeds its alpha, the
/// bitmap can't be premultiplied and its colours are kept as they are.
fn to_rgba(mut pixels: Vec<u8>) -> Vec<u8> {
    let (quads, _) = pixels.as_chunks::<4>();
    let premultiplied = quads
        .iter()
        .all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]);
    let has_alpha = quads.iter().any(|p| p[3] != 0);
    for p in pixels.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
        if !has_alpha {
            p[3] = 255;
        } else if premultiplied && p[3] != 0 && p[3] != 255 {
            let a = u32::from(p[3]);
            for c in &mut p[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    pixels
}

/// A minimal PNG: 8-bit RGBA, no filtering, stored (uncompressed) deflate.
/// Icons are a few kilobytes, so compression isn't worth a dependency.
fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let row = width as usize * 4;
    let mut raw = Vec::with_capacity((row + 1) * height as usize);
    for line in rgba.chunks_exact(row) {
        raw.push(0); // filter: none
        raw.extend_from_slice(line);
    }

    let mut zlib = vec![0x78, 0x01];
    let mut blocks = raw.chunks(0xFFFF).peekable();
    if blocks.peek().is_none() {
        zlib.extend_from_slice(&[1, 0, 0, 0xFF, 0xFF]);
    }
    while let Some(block) = blocks.next() {
        let len = block.len() as u16;
        zlib.push(u8::from(blocks.peek().is_none()));
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(block);
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit, RGBA, deflate, no filter, no interlace

    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut png, b"IHDR", &ihdr);
    chunk(&mut png, b"IDAT", &zlib);
    chunk(&mut png, b"IEND", &[]);
    png
}

fn chunk(png: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    png.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = png.len();
    png.extend_from_slice(kind);
    png.extend_from_slice(data);
    let crc = crc32(&png[start..]);
    png.extend_from_slice(&crc.to_be_bytes());
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in bytes {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksums_match_known_values() {
        assert_eq!(crc32(b"IEND"), 0xAE42_6082);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
    }

    #[test]
    fn png_has_signature_and_chunks() {
        let png = encode_png(2, 1, &[255, 0, 0, 255, 0, 0, 255, 128]);
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(&png[12..16], b"IHDR");
        assert!(png.ends_with(&[b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82]));
    }

    #[test]
    fn premultiplied_alpha_is_undone() {
        // BGRA, half-transparent red premultiplied: (0, 0, 128, 128).
        assert_eq!(to_rgba(vec![0, 0, 128, 128]), vec![255, 0, 0, 128]);
    }

    #[test]
    fn opaque_without_alpha_channel() {
        assert_eq!(to_rgba(vec![10, 20, 30, 0]), vec![30, 20, 10, 255]);
    }

    #[test]
    fn finds_programs_on_the_search_path() {
        let path = find("cmd.exe").expect("cmd.exe is on the search path");
        assert!(path.ends_with("cmd.exe"));
    }

    #[test]
    fn loads_an_icon() {
        let icons = load(vec![
            "cmd.exe".to_string(),
            "no-such-program.exe".to_string(),
        ]);
        let png = icons.get("cmd.exe").expect("cmd.exe has an icon");
        assert!(png.starts_with(b"\x89PNG"));
        assert!(!icons.contains_key("no-such-program.exe"));
    }
}
