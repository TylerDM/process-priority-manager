//! Minimal HTTPS GET over WinHTTP, which uses the system's proxy settings and
//! certificate store.

use std::ffi::c_void;
use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

/// Closes a WinHTTP handle when dropped.
struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn handle(raw: *mut c_void, what: &str) -> Result<Handle, String> {
    if raw.is_null() {
        Err(format!(
            "{what} failed: {}",
            windows::core::Error::from_thread().message()
        ))
    } else {
        Ok(Handle(raw))
    }
}

fn fail(what: &str, e: windows::core::Error) -> String {
    format!("{what} failed: {}", e.message())
}

/// A request whose response headers have arrived. The fields close in this
/// order: the request before the connection and session it belongs to.
struct Response {
    request: Handle,
    _connection: Handle,
    _session: Handle,
    status: u32,
}

/// Requests `url` (https only), following redirects if asked to.
fn send(url: &str, follow_redirects: bool) -> Result<Response, String> {
    unsafe {
        let mut host = [0u16; 256];
        let mut path = vec![0u16; 4096];
        let mut query = vec![0u16; 4096];
        let mut parts = URL_COMPONENTS {
            dwStructSize: size_of::<URL_COMPONENTS>() as u32,
            lpszHostName: PWSTR(host.as_mut_ptr()),
            dwHostNameLength: host.len() as u32,
            lpszUrlPath: PWSTR(path.as_mut_ptr()),
            dwUrlPathLength: path.len() as u32,
            lpszExtraInfo: PWSTR(query.as_mut_ptr()),
            dwExtraInfoLength: query.len() as u32,
            ..Default::default()
        };
        let wide: Vec<u16> = url.encode_utf16().collect();
        WinHttpCrackUrl(&wide, 0, &mut parts).map_err(|e| fail("Parsing the URL", e))?;
        if parts.nScheme != WINHTTP_INTERNET_SCHEME_HTTPS {
            return Err(format!("Not an https URL: {url}"));
        }
        // Path plus query string, null-terminated.
        let mut target: Vec<u16> = path[..parts.dwUrlPathLength as usize].to_vec();
        target.extend_from_slice(&query[..parts.dwExtraInfoLength as usize]);
        target.push(0);

        let agent = HSTRING::from(format!(
            "ProcessPriorityManager/{}",
            env!("CARGO_PKG_VERSION")
        ));
        let session = handle(
            WinHttpOpen(
                &agent,
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            ),
            "Opening a WinHTTP session",
        )?;
        let connection = handle(
            WinHttpConnect(session.0, PCWSTR(host.as_ptr()), parts.nPort, 0),
            "Connecting",
        )?;
        let request = handle(
            WinHttpOpenRequest(
                connection.0,
                w!("GET"),
                PCWSTR(target.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            ),
            "Opening the request",
        )?;

        if !follow_redirects {
            WinHttpSetOption(
                Some(request.0),
                WINHTTP_OPTION_DISABLE_FEATURE,
                Some(&WINHTTP_DISABLE_REDIRECTS.to_ne_bytes()),
            )
            .map_err(|e| fail("Turning off redirects", e))?;
        }

        WinHttpSendRequest(request.0, None, None, 0, 0, 0)
            .map_err(|e| fail("Sending the request", e))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())
            .map_err(|e| fail("Receiving the response", e))?;

        let mut status = 0u32;
        let mut size = size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut c_void),
            &mut size,
            std::ptr::null_mut(),
        )
        .map_err(|e| fail("Reading the status", e))?;
        Ok(Response {
            request,
            _connection: connection,
            _session: session,
            status,
        })
    }
}

/// Returns the status code of `url` and, if it redirects, where to.
pub fn redirect(url: &str) -> Result<(u32, Option<String>), String> {
    let response = send(url, false)?;
    let mut location = [0u16; 4096];
    let mut size = size_of_val(&location) as u32;
    // Fails when there is no Location header: not a redirect.
    let found = unsafe {
        WinHttpQueryHeaders(
            response.request.0,
            WINHTTP_QUERY_LOCATION,
            PCWSTR::null(),
            Some(location.as_mut_ptr().cast()),
            &mut size,
            std::ptr::null_mut(),
        )
    };
    // The size comes back in bytes, without the terminating null.
    let location = found
        .ok()
        .map(|()| String::from_utf16_lossy(&location[..size as usize / 2]));
    Ok((response.status, location))
}

/// Fetches `url`, following redirects, and returns the status code and body.
pub fn get(url: &str) -> Result<(u32, Vec<u8>), String> {
    let Response {
        ref request,
        status,
        ..
    } = send(url, true)?;
    unsafe {
        let mut body = Vec::new();
        loop {
            let mut available = 0u32;
            WinHttpQueryDataAvailable(request.0, &mut available)
                .map_err(|e| fail("Reading the response", e))?;
            if available == 0 {
                break;
            }
            let start = body.len();
            body.resize(start + available as usize, 0);
            let mut read = 0u32;
            WinHttpReadData(
                request.0,
                body[start..].as_mut_ptr() as *mut c_void,
                available,
                &mut read,
            )
            .map_err(|e| fail("Reading the response", e))?;
            body.truncate(start + read as usize);
        }
        Ok((status, body))
    }
}
