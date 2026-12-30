use crate::{
    import::MAX_BYTES,
    library::{MAX_ADDRESS, address},
};
use anyhow::{Context, Result, ensure};
use std::{
    ffi::c_void,
    io,
    ptr::{null, null_mut},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use url::{Position, Url};
use windows_sys::{Win32::Networking::WinHttp::*, core::w};

pub enum Response {
    Body(Vec<u8>),
    Redirect(String),
}

struct Handle(*mut c_void);

impl Handle {
    fn new(ptr: *mut c_void) -> io::Result<Self> {
        if ptr.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(ptr))
        }
    }

    fn option(&self, key: u32, value: u32) -> io::Result<()> {
        unsafe { check(WinHttpSetOption(self.0, key, (&raw const value).cast(), 4)) }
    }

    fn status(&self) -> io::Result<u32> {
        let mut code = 0u32;
        let mut length = 4;
        unsafe {
            check(WinHttpQueryHeaders(
                self.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&raw mut code).cast(),
                &mut length,
                null_mut(),
            ))?;
        }
        Ok(code)
    }

    fn redirect(&self, url: &Url) -> Result<Response> {
        let mut text = [0u16; MAX_ADDRESS + 1];
        let mut length = size_of_val(&text) as u32;
        unsafe {
            check(WinHttpQueryHeaders(
                self.0,
                WINHTTP_QUERY_LOCATION,
                null(),
                text.as_mut_ptr().cast(),
                &mut length,
                null_mut(),
            ))
            .context("Redirect missing its destination. Enter the final feed URL instead.")?;
        }
        let target = String::from_utf16(&text[..length as usize / 2])?;
        let url = url.join(target.trim_end_matches('\0'))?;
        Ok(Response::Redirect(address(url.as_str())?.into()))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub fn fetch(url: &Url, cancel: &AtomicBool) -> Result<Response> {
    let start = Instant::now();
    let active = || -> Result<()> {
        ensure!(!cancel.load(Ordering::Relaxed), "Import cancelled.");
        ensure!(
            start.elapsed() < Duration::from_secs(30),
            "The download timed out. Try again."
        );
        Ok(())
    };
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let host = wide(url.host_str().context("Missing server name.")?);
    let path = wide(&url[Position::BeforePath..]);
    let port = url.port_or_known_default().context("Missing port.")?;
    let mut flags = WINHTTP_FLAG_ESCAPE_DISABLE;
    if url.scheme() == "https" {
        flags |= WINHTTP_FLAG_SECURE;
    }
    // Synchronous WinHTTP runs exclusively on the import worker. All pointer arguments
    // outlive their calls, and handles close in request, connection, session order.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("Radio/1.0"),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            null(),
            null(),
            0,
        ))?;
        check(WinHttpSetTimeouts(session.0, 5000, 7000, 7000, 7000))?;
        let connection = Handle::new(WinHttpConnect(session.0, host.as_ptr(), port, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            path.as_ptr(),
            null(),
            null(),
            null(),
            flags,
        ))?;
        request.option(
            WINHTTP_OPTION_DISABLE_FEATURE,
            WINHTTP_DISABLE_AUTHENTICATION | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS,
        )?;
        request.option(
            WINHTTP_OPTION_DECOMPRESSION,
            WINHTTP_DECOMPRESSION_FLAG_GZIP | WINHTTP_DECOMPRESSION_FLAG_DEFLATE,
        )?;
        active()?;
        check(WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0))
            .context("Could not connect. Check the URL, network and server certificate.")?;
        active()?;
        check(WinHttpReceiveResponse(request.0, null_mut()))
            .context("The server did not respond. Try again.")?;
        let status = request.status()?;
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            return request.redirect(url);
        }
        ensure!(
            status == 200,
            "HTTP {status}. Check the public feed or playlist address."
        );
        let mut body = Vec::new();
        let mut buffer = [0u8; 16 * 1024];
        loop {
            active()?;
            let mut read = 0;
            check(WinHttpReadData(
                request.0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut read,
            ))
            .context("Download interrupted. Check your connection and retry.")?;
            if read == 0 {
                break;
            }
            ensure!(
                body.len() + read as usize <= MAX_BYTES,
                "Response exceeds 4 MiB. Use a smaller feed or add a live stream as a single station."
            );
            body.extend_from_slice(&buffer[..read as usize]);
        }
        Ok(Response::Body(body))
    }
}
