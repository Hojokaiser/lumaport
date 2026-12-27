//! dnssd.dll for UxPlay: the seven functions of Apple's DNS-SD interface that UxPlay looks up,
//! written anew on top of the discovery that Windows 10 and 11 have built in (dnsapi.dll).
//! LumaPort puts it beside uxplay.exe if Bonjour isn't installed, so nothing goes into Windows itself.
//!
//! No other program should use it: it has only what UxPlay calls.
#![allow(non_snake_case, clippy::missing_safety_doc)]
#![cfg_attr(not(windows), allow(dead_code))]

use std::ffi::{c_char, c_void, CStr};

const OK: i32 = 0;
const UNKNOWN: i32 = -65537;
const BAD_PARAM: i32 = -65540;
const INVALID: i32 = -65549;

/// The caller's 16 bytes; the first ones hold the address of our bytes.
#[repr(C)]
pub struct TxtRecordRef {
    data: *mut Vec<u8>,
    rest: u64,
}

#[no_mangle]
pub unsafe extern "system" fn TXTRecordCreate(record: *mut TxtRecordRef, _length: u16, _buffer: *mut c_void) {
    record.write(TxtRecordRef { data: Box::into_raw(Box::default()), rest: 0 });
}

#[no_mangle]
pub unsafe extern "system" fn TXTRecordDeallocate(record: *mut TxtRecordRef) {
    let data = std::mem::replace(&mut (*record).data, std::ptr::null_mut());
    if !data.is_null() {
        drop(Box::from_raw(data));
    }
}

#[no_mangle]
pub unsafe extern "system" fn TXTRecordSetValue(record: *mut TxtRecordRef, key: *const c_char, size: u8, value: *const c_void) -> i32 {
    if key.is_null() || (*record).data.is_null() {
        return BAD_PARAM;
    }
    let key = CStr::from_ptr(key).to_bytes();
    let value = (!value.is_null()).then(|| std::slice::from_raw_parts(value.cast::<u8>(), size.into()));
    match set(&mut *(*record).data, key, value) {
        true => OK,
        false => INVALID,
    }
}

#[no_mangle]
pub unsafe extern "system" fn TXTRecordGetLength(record: *const TxtRecordRef) -> u16 {
    (*record).data.as_ref().map_or(0, |d| d.len() as u16)
}

#[no_mangle]
pub unsafe extern "system" fn TXTRecordGetBytesPtr(record: *const TxtRecordRef) -> *const c_void {
    (*record).data.as_ref().map_or(std::ptr::null(), |d| d.as_ptr().cast())
}

/// The entries of a TXT record: each one is its length and then "key=value".
fn entries(mut data: &[u8]) -> impl Iterator<Item = &[u8]> {
    std::iter::from_fn(move || {
        let (&n, rest) = data.split_first()?;
        let (entry, rest) = rest.split_at_checked(n.into())?;
        data = rest;
        Some(entry)
    })
}

fn split(entry: &[u8]) -> (&[u8], &[u8]) {
    match entry.iter().position(|&b| b == b'=') {
        Some(i) => (&entry[..i], &entry[i + 1..]),
        None => (entry, &[]),
    }
}

/// Sets a value; one with the same key is replaced.
fn set(data: &mut Vec<u8>, key: &[u8], value: Option<&[u8]>) -> bool {
    let mut entry = key.to_vec();
    if let Some(value) = value {
        entry.push(b'=');
        entry.extend_from_slice(value);
    }
    let Ok(size) = u8::try_from(entry.len()) else { return false };
    if key.is_empty() || key.contains(&b'=') {
        return false;
    }
    let mut new = Vec::with_capacity(data.len() + entry.len() + 1);
    for old in entries(data).filter(|e| !split(e).0.eq_ignore_ascii_case(key)) {
        new.push(old.len() as u8);
        new.extend_from_slice(old);
    }
    new.push(size);
    new.extend_from_slice(&entry);
    if new.len() > u16::MAX.into() {
        return false;
    }
    *data = new;
    true
}

/// "Living Room" and "_airplay._tcp" as Windows wants them.
fn full_name(name: &str, kind: &str) -> String {
    format!("{name}.{}.local", kind.trim_end_matches('.'))
}

#[cfg(windows)]
mod service {
    use super::*;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
    use windows_sys::Win32::NetworkManagement::Dns::*;
    use windows_sys::Win32::System::SystemInformation::{ComputerNameDnsHostname, GetComputerNameExW};
    use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};

    /// "The answer comes later", what both calls return when all is well.
    const DNS_REQUEST_PENDING: u32 = 9506;

    /// Everything Windows may still read until the service is signed off.
    pub struct Service {
        request: DNS_SERVICE_REGISTER_REQUEST,
        _instance: Box<DNS_SERVICE_INSTANCE>,
        _texts: Vec<Vec<u16>>,
        _lists: [Vec<*mut u16>; 2],
        answer: Box<Answer>,
    }

    struct Answer {
        event: HANDLE,
        status: std::sync::atomic::AtomicU32,
    }

    unsafe extern "system" fn answered(status: u32, context: *const c_void, instance: *const DNS_SERVICE_INSTANCE) {
        let answer = &*context.cast::<Answer>();
        answer.status.store(status, std::sync::atomic::Ordering::SeqCst);
        if !instance.is_null() {
            DnsServiceFreeInstance(instance);
        }
        SetEvent(answer.event);
    }

    impl Service {
        /// Windows' answer; `None` if it takes too long.
        unsafe fn wait(&self) -> Option<u32> {
            (WaitForSingleObject(self.answer.event, 3000) == WAIT_OBJECT_0)
                .then(|| self.answer.status.load(std::sync::atomic::Ordering::SeqCst))
        }

        unsafe fn close(self: Box<Self>) {
            CloseHandle(self.answer.event);
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    fn host() -> Option<String> {
        let mut buffer = [0u16; 256];
        let mut size = buffer.len() as u32;
        // SAFETY: the pointer and size are those of the array.
        let ok = unsafe { GetComputerNameExW(ComputerNameDnsHostname, buffer.as_mut_ptr(), &mut size) } != 0;
        ok.then(|| format!("{}.local", String::from_utf16_lossy(&buffer[..size as usize])))
    }

    #[no_mangle]
    pub unsafe extern "system" fn DNSServiceRegister(
        service: *mut *mut Service,
        _flags: u32,
        interface: u32,
        name: *const c_char,
        kind: *const c_char,
        _domain: *const c_char,
        _host: *const c_char,
        port: u16,
        length: u16,
        txt: *const c_void,
        _callback: *const c_void,
        _context: *mut c_void,
    ) -> i32 {
        if service.is_null() || name.is_null() || kind.is_null() {
            return BAD_PARAM;
        }
        *service = null_mut();
        let Some(host) = host() else { return UNKNOWN };
        let txt = if txt.is_null() { &[] } else { std::slice::from_raw_parts(txt.cast::<u8>(), length.into()) };
        let mut texts = vec![wide(&full_name(&CStr::from_ptr(name).to_string_lossy(), &CStr::from_ptr(kind).to_string_lossy())), wide(&host)];
        for entry in entries(txt) {
            let (key, value) = split(entry);
            texts.push(wide(&String::from_utf8_lossy(key)));
            texts.push(wide(&String::from_utf8_lossy(value)));
        }
        let mut lists = [Vec::new(), Vec::new()];
        for pair in texts[2..].chunks_exact_mut(2) {
            lists[0].push(pair[0].as_mut_ptr());
            lists[1].push(pair[1].as_mut_ptr());
        }
        let mut instance = Box::new(DNS_SERVICE_INSTANCE {
            pszInstanceName: texts[0].as_mut_ptr(),
            pszHostName: texts[1].as_mut_ptr(),
            wPort: u16::from_be(port),
            dwPropertyCount: lists[0].len() as u32,
            keys: lists[0].as_mut_ptr(),
            values: lists[1].as_mut_ptr(),
            dwInterfaceIndex: interface,
            ..Default::default()
        });
        let event = CreateEventW(null(), 0, 0, null());
        if event.is_null() {
            return UNKNOWN;
        }
        let answer = Box::new(Answer { event, status: Default::default() });
        let request = DNS_SERVICE_REGISTER_REQUEST {
            Version: DNS_QUERY_REQUEST_VERSION1,
            InterfaceIndex: interface,
            pServiceInstance: &mut *instance,
            pRegisterCompletionCallback: Some(answered),
            pQueryContext: (&raw const *answer).cast_mut().cast(),
            ..Default::default()
        };
        let new = Box::new(Service { request, _instance: instance, _texts: texts, _lists: lists, answer });
        if DnsServiceRegister(&new.request, null_mut()) != DNS_REQUEST_PENDING {
            new.close();
            return UNKNOWN;
        }
        match new.wait() {
            Some(status) if status != 0 => {
                new.close();
                UNKNOWN
            }
            // Also if it takes longer: without a network, Windows answers when there is one.
            _ => {
                *service = Box::into_raw(new);
                OK
            }
        }
    }

    #[no_mangle]
    pub unsafe extern "system" fn DNSServiceRefDeallocate(service: *mut Service) {
        if service.is_null() {
            return;
        }
        let old = Box::from_raw(service);
        if DnsServiceDeRegister(&old.request, null_mut()) == DNS_REQUEST_PENDING && old.wait().is_none() {
            // Windows may still use it.
            std::mem::forget(old);
        } else {
            old.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn txt_record_as_uxplay_uses_it() {
        // SAFETY: used in the documented order, with valid pointers.
        unsafe {
            let mut record = std::mem::MaybeUninit::<TxtRecordRef>::uninit();
            assert_eq!(std::mem::size_of_val(&record), 16);
            let r = record.as_mut_ptr();
            TXTRecordCreate(r, 0, std::ptr::null_mut());
            for (key, value) in [(c"pw", "false"), (c"sf", "0x4"), (c"vs", "220.68"), (c"sf", "0x8c")] {
                assert_eq!(TXTRecordSetValue(r, key.as_ptr(), value.len() as u8, value.as_ptr().cast()), OK);
            }
            let bytes = std::slice::from_raw_parts(TXTRecordGetBytesPtr(r).cast::<u8>(), TXTRecordGetLength(r).into());
            assert_eq!(bytes, b"\x08pw=false\x09vs=220.68\x07sf=0x8c");
            let pairs: Vec<_> = entries(bytes).map(split).collect();
            assert_eq!(pairs, [(&b"pw"[..], &b"false"[..]), (b"vs", b"220.68"), (b"sf", b"0x8c")]);
            TXTRecordDeallocate(r);
            assert_eq!(TXTRecordGetLength(r), 0);
        }
    }

    #[test]
    fn bad_values_are_refused() {
        let mut data = Vec::new();
        assert!(!set(&mut data, b"", Some(b"x")) && !set(&mut data, b"a=b", None) && !set(&mut data, b"k", Some(&[b'x'; 254])));
        assert!(data.is_empty());
        assert!(set(&mut data, b"k", Some(&[b'x'; 253])));
        // Cut off in the middle: ends without a panic.
        assert_eq!(entries(b"\x03a=b\x09c").count(), 1);
    }

    #[test]
    fn names() {
        assert_eq!(full_name("Living Room", "_airplay._tcp"), "Living Room._airplay._tcp.local");
        assert_eq!(full_name("AABB@TV", "_raop._tcp."), "AABB@TV._raop._tcp.local");
    }
}
