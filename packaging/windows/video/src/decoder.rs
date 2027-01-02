//! The video decoders of LumaPort on Windows.
//!
//! * H.264: Microsoft's own, which is part of Windows 10 and 11 (on the graphics card or on the
//!   processor), or Cisco's OpenH264, which LumaPort downloads from Cisco if Microsoft's doesn't work.
//! * H.265, for 4K: only Microsoft's HEVC extension, if it is installed.
//!
//! Microsoft's is asked for by its class ID, so a codec by anyone else is never used. Media Foundation
//! is loaded at run time: the N editions of Windows don't have it, and LumaPort must start there too.
//!
//! Used twice: by libgstlumaport.dll inside UxPlay, and by lumaport.exe, which tries a decoder out in
//! a process of its own first. The same way as in LumaCast, the sister app.

use std::ffi::{c_int, c_long, c_uchar, c_uint, c_void, CStr};
use std::mem::ManuallyDrop;
use std::sync::OnceLock;

use windows::core::{Interface, GUID, HRESULT, HSTRING, PCSTR, PCWSTR};
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO};
use windows::Win32::System::Com::{CoCreateInstance, CoDecrementMTAUsage, CoIncrementMTAUsage, CoTaskMemFree, CLSCTX_INPROC_SERVER, CO_MTA_USAGE_COOKIE};
use windows::Win32::System::LibraryLoader::*;

pub type Result<T> = std::result::Result<T, String>;

/// CLSID_CMSH264DecoderMFT
const MICROSOFT_H264: GUID = GUID::from_u128(0x62CE7E72_4C71_4D20_B15D_452831A87D9D);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Codec {
    H264,
    H265,
}

/// A decoded picture: NV12 (two planes) or I420 (three), each with the bytes from row to row.
pub struct Frame<'a> {
    pub width: usize,
    pub height: usize,
    pub planes: [(&'a [u8], usize); 3],
    pub time: Option<u64>,
}

impl Frame<'_> {
    pub fn is_nv12(&self) -> bool {
        self.planes[2].0.is_empty()
    }

    /// For each plane: the bytes of a row and its rows, and in GStreamer's layout the bytes from row
    /// to row and the size of the plane (the first one has an even number of rows).
    fn layout(&self) -> [(usize, usize, usize, usize); 3] {
        let (half, rows) = (self.width.div_ceil(2), self.height.div_ceil(2));
        let (step, half_step) = (self.width.next_multiple_of(4), half.next_multiple_of(4));
        let first = (self.width, self.height, step, step * 2 * rows);
        match self.is_nv12() {
            true => [first, (2 * half, rows, step, step * rows), (0, 0, 0, 0)],
            false => [first, (half, rows, half_step, half_step * rows), (half, rows, half_step, half_step * rows)],
        }
    }

    pub fn size(&self) -> usize {
        self.layout().iter().map(|l| l.3).sum()
    }

    /// Copies the picture the way GStreamer expects it. False if it doesn't fit.
    pub fn copy_to(&self, out: &mut [u8]) -> bool {
        let mut at = 0;
        for ((from, step), (bytes, rows, stride, size)) in self.planes.iter().zip(self.layout()) {
            for row in 0..rows {
                let (Some(from), Some(to)) = (from.get(row * step..row * step + bytes), out.get_mut(at + row * stride..at + row * stride + bytes)) else {
                    return false;
                };
                to.copy_from_slice(from);
            }
            at += size;
        }
        true
    }
}

pub enum Decoder {
    Microsoft(Microsoft),
    Cisco(Cisco),
}

impl Decoder {
    /// `how`: "card", "processor", or the path of Cisco's library.
    pub fn new(codec: Codec, how: &std::ffi::OsStr, size: (u32, u32)) -> Result<Decoder> {
        match how.to_str() {
            Some("card") => Microsoft::new(codec, true, size).map(Decoder::Microsoft),
            Some("processor") => Microsoft::new(codec, false, size).map(Decoder::Microsoft),
            _ if codec == Codec::H264 => Cisco::new(how).map(Decoder::Cisco),
            _ => Err("only Microsoft's decoder is used for H.265".into()),
        }
    }

    /// Decodes the data of one picture and hands over what is finished. After an error, this
    /// decoder is of no more use; damaged data alone is no error.
    pub fn decode(&mut self, data: &[u8], time: Option<u64>, out: &mut dyn FnMut(&Frame)) -> Result<()> {
        match self {
            Decoder::Microsoft(d) => d.decode(data, time, out),
            Decoder::Cisco(d) => {
                d.decode(data, time, out);
                Ok(())
            }
        }
    }

    /// The pictures still inside; `skip` forgets them.
    pub fn finish(&mut self, skip: bool, out: &mut dyn FnMut(&Frame)) {
        if let Decoder::Microsoft(d) = self {
            d.finish(skip, out);
        }
    }

    pub fn version(&self) -> Option<String> {
        match self {
            Decoder::Microsoft(d) => file_version(&d.file),
            Decoder::Cisco(d) => d.version(),
        }
    }
}

/// Decodes a small picture, left half dark and right half light, and looks at the result.
/// Returns the decoder's version.
pub fn try_out(codec: Codec, how: &std::ffi::OsStr) -> Result<String> {
    let mut decoder = Decoder::new(codec, how, (128, 128))?;
    let data: &[u8] = match codec {
        Codec::H264 => include_bytes!("test.h264"),
        Codec::H265 => include_bytes!("test.h265"),
    };
    let mut good = false;
    let mut look = |f: &Frame| {
        let y = |x: usize, row: usize| f.planes[0].0.get(row * f.planes[0].1 + x).copied().unwrap_or(0);
        // The size and the brightness, and that the colours are grey.
        let grey = |p: &(&[u8], usize)| p.0.get(..32).is_none_or(|c| c.iter().all(|c| c.abs_diff(128) < 12));
        good = (f.width, f.height) == (128, 128)
            && [(10, 10), (40, 64), (50, 120)].iter().all(|&(x, r)| y(x, r).abs_diff(50) < 12)
            && [(80, 10), (100, 64), (120, 120)].iter().all(|&(x, r)| y(x, r).abs_diff(200) < 12)
            && f.planes[1..].iter().all(grey);
    };
    decoder.decode(data, Some(0), &mut look)?;
    decoder.finish(false, &mut look);
    if !good {
        return Err("the test picture came out wrong".into());
    }
    Ok(decoder.version().unwrap_or_default())
}

// ---------------------------------------------------------------- Windows' libraries

fn text(what: &'static str) -> impl Fn(windows::core::Error) -> String {
    move |e| format!("{what}: {e}")
}

fn system_library(name: &str) -> Result<HMODULE> {
    // SAFETY: loads a library from Windows' own folder only. It stays loaded.
    unsafe { LoadLibraryExW(&HSTRING::from(name), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.map_err(text("a part of Windows is missing"))
}

fn symbol(library: HMODULE, name: &CStr) -> Result<unsafe extern "system" fn() -> isize> {
    // SAFETY: the library is loaded and the name ends with NUL.
    unsafe { GetProcAddress(library, PCSTR(name.as_ptr().cast())) }.ok_or_else(|| format!("no {}", name.to_string_lossy()))
}

/// "10.0.26100.1", from the file itself.
pub fn file_version(file: &HSTRING) -> Option<String> {
    // SAFETY: the buffer has the size Windows asked for and outlives `info`, which points into it.
    unsafe {
        let mut data = vec![0u8; GetFileVersionInfoSizeW(file, None) as usize];
        if data.is_empty() {
            return None;
        }
        GetFileVersionInfoW(file, None, data.len() as u32, data.as_mut_ptr().cast()).ok()?;
        let (mut info, mut len) = (std::ptr::null_mut::<c_void>(), 0u32);
        if !VerQueryValueW(data.as_ptr().cast(), windows::core::w!(r"\"), &mut info, &mut len).as_bool() || (len as usize) < size_of::<VS_FIXEDFILEINFO>() {
            return None;
        }
        let v = info.cast::<VS_FIXEDFILEINFO>().read_unaligned();
        Some([v.dwFileVersionMS >> 16, v.dwFileVersionMS & 0xFFFF, v.dwFileVersionLS >> 16, v.dwFileVersionLS & 0xFFFF].map(|n| n.to_string()).join("."))
    }
}

type Create = unsafe extern "system" fn(*mut *mut c_void) -> HRESULT;

struct MediaFoundation {
    startup: unsafe extern "system" fn(u32, u32) -> HRESULT,
    shutdown: unsafe extern "system" fn() -> HRESULT,
    media_type: Create,
    sample: Create,
    memory: unsafe extern "system" fn(u32, *mut *mut c_void) -> HRESULT,
    device_manager: unsafe extern "system" fn(*mut u32, *mut *mut c_void) -> HRESULT,
    #[allow(clippy::type_complexity)]
    find: unsafe extern "system" fn(GUID, MFT_ENUM_FLAG, *const MFT_REGISTER_TYPE_INFO, *const MFT_REGISTER_TYPE_INFO, *mut *mut Option<IMFActivate>, *mut u32) -> HRESULT,
}

fn media_foundation() -> Result<&'static MediaFoundation> {
    static LOADED: OnceLock<Result<MediaFoundation>> = OnceLock::new();
    let load = || {
        let lib = system_library("mfplat.dll")?;
        // SAFETY: these functions have the signatures of mfapi.h.
        unsafe {
            Ok(MediaFoundation {
                startup: std::mem::transmute(symbol(lib, c"MFStartup")?),
                shutdown: std::mem::transmute(symbol(lib, c"MFShutdown")?),
                media_type: std::mem::transmute(symbol(lib, c"MFCreateMediaType")?),
                sample: std::mem::transmute(symbol(lib, c"MFCreateSample")?),
                memory: std::mem::transmute(symbol(lib, c"MFCreateMemoryBuffer")?),
                device_manager: std::mem::transmute(symbol(lib, c"MFCreateDXGIDeviceManager")?),
                find: std::mem::transmute(symbol(lib, c"MFTEnumEx")?),
            })
        }
    };
    LOADED.get_or_init(load).as_ref().map_err(Clone::clone)
}

/// Takes over an interface that a C function returned.
fn created<T: Interface>(result: HRESULT, raw: *mut c_void) -> Result<T> {
    result.ok().map_err(text("Media Foundation"))?;
    // SAFETY: the function succeeded and gave us one reference to an interface of this type.
    (!raw.is_null()).then(|| unsafe { T::from_raw(raw) }).ok_or_else(|| "nothing created".into())
}

/// COM and Media Foundation, for as long as a decoder exists, on whatever thread it is used.
struct Running {
    mf: &'static MediaFoundation,
    com: CO_MTA_USAGE_COOKIE,
}

impl Running {
    fn start() -> Result<Self> {
        let mf = media_foundation()?;
        // SAFETY: balanced in Drop.
        unsafe {
            let com = CoIncrementMTAUsage().map_err(text("COM"))?;
            if let Err(e) = (mf.startup)(MF_VERSION, MFSTARTUP_LITE).ok() {
                let _ = CoDecrementMTAUsage(com);
                return Err(text("starting Media Foundation")(e));
            }
            Ok(Self { mf, com })
        }
    }

    fn media_type(&self) -> Result<IMFMediaType> {
        let mut raw = std::ptr::null_mut();
        // SAFETY: plain call; `created` takes the reference over.
        unsafe { created((self.mf.media_type)(&mut raw), raw) }
    }

    /// An empty sample with a memory buffer of this size.
    fn sample(&self, bytes: u32) -> Result<IMFSample> {
        // SAFETY: as above.
        unsafe {
            let mut raw = std::ptr::null_mut();
            let buffer: IMFMediaBuffer = created((self.mf.memory)(bytes, &mut raw), raw)?;
            let mut raw = std::ptr::null_mut();
            let sample: IMFSample = created((self.mf.sample)(&mut raw), raw)?;
            sample.AddBuffer(&buffer).map_err(text("a buffer"))?;
            Ok(sample)
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // SAFETY: balanced with `start`; the decoder and its samples are already released.
        unsafe {
            let _ = (self.mf.shutdown)();
            let _ = CoDecrementMTAUsage(self.com);
        }
    }
}

// ---------------------------------------------------------------- Microsoft's decoders

/// How the decoder lays out its pictures (NV12), and what is meant to be seen of them.
#[derive(Clone, Copy, Default)]
struct Format {
    height: usize,
    stride: usize,
    visible: (usize, usize),
}

/// Fields are released in this order: `running` last.
pub struct Microsoft {
    /// Memory for pictures, if the decoder doesn't bring its own.
    output: Option<IMFSample>,
    transform: IMFTransform,
    _manager: Option<IMFDXGIDeviceManager>,
    running: Running,
    format: Format,
    file: HSTRING,
    fed: i64,
}

// SAFETY: used by one thread at a time, in the multithreaded apartment that `Running` keeps alive.
unsafe impl Send for Microsoft {}

impl Microsoft {
    fn new(codec: Codec, card: bool, (width, height): (u32, u32)) -> Result<Self> {
        let running = Running::start()?;
        let transform = match codec {
            // SAFETY: plain COM calls with valid arguments, here and below.
            Codec::H264 => unsafe { CoCreateInstance(&MICROSOFT_H264, None, CLSCTX_INPROC_SERVER) }.map_err(text("Windows has no H.264 decoder"))?,
            Codec::H265 => hevc_extension(running.mf)?,
        };
        let file = file_of(&transform);
        // SAFETY: see above.
        unsafe {
            // Hand out each picture at once instead of collecting several first.
            if let Ok(attributes) = transform.GetAttributes() {
                let _ = attributes.SetUINT32(&MF_LOW_LATENCY, 1);
            }
            let manager = if card { Some(graphics_card(running.mf)?) } else { None };
            if let Some(manager) = &manager {
                transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize).map_err(text("the graphics card"))?;
            }
            let input = running.media_type()?;
            // Unknown until the first picture: the decoder corrects it then.
            let (width, height) = if width == 0 || height == 0 { (1920, 1080) } else { (width, height) };
            let subtype = if codec == Codec::H264 { MFVideoFormat_H264 } else { MFVideoFormat_HEVC };
            input
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .and_then(|()| input.SetGUID(&MF_MT_SUBTYPE, &subtype))
                .and_then(|()| input.SetUINT64(&MF_MT_FRAME_SIZE, u64::from(width) << 32 | u64::from(height)))
                .and_then(|()| input.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_MixedInterlaceOrProgressive.0 as u32))
                .and_then(|()| transform.SetInputType(0, &input, 0))
                .map_err(text("the decoder's input"))?;
            let mut decoder = Self { output: None, transform, _manager: manager, running, format: Format::default(), file, fed: 0 };
            decoder.choose_output()?;
            let _ = decoder.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
            let _ = decoder.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);
            Ok(decoder)
        }
    }

    /// Asks for NV12 pictures and reads how they are laid out.
    fn choose_output(&mut self) -> Result<()> {
        self.output = None;
        let mut index = 0;
        loop {
            // SAFETY: see `new`.
            unsafe {
                let output = self.transform.GetOutputAvailableType(0, index).map_err(text("the decoder offers no NV12 pictures"))?;
                index += 1;
                if output.GetGUID(&MF_MT_SUBTYPE) != Ok(MFVideoFormat_NV12) {
                    continue;
                }
                self.transform.SetOutputType(0, &output, 0).map_err(text("the decoder's output"))?;
                let size = output.GetUINT64(&MF_MT_FRAME_SIZE).map_err(text("the picture's size"))?;
                let (width, height) = ((size >> 32) as usize, size as u32 as usize);
                let stride = output.GetUINT32(&MF_MT_DEFAULT_STRIDE).map_or(width, |s| s as i32 as usize);
                if width == 0 || height == 0 || width > 8192 || height > 8192 || stride < width || stride > 16384 {
                    return Err(format!("unusable pictures: {width}x{height}, {stride}"));
                }
                // MFVideoArea: two offsets of 4 bytes each, then width and height (1080 of 1088 rows).
                let mut area = [0u8; 16];
                let known = output.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut area, None).is_ok();
                let number = |at: usize| u32::from_le_bytes([area[at], area[at + 1], area[at + 2], area[at + 3]]) as usize;
                let visible = if known && number(8) > 0 && number(12) > 0 { (number(8).min(width), number(12).min(height)) } else { (width, height) };
                self.format = Format { height, stride, visible };
                return Ok(());
            }
        }
    }

    fn decode(&mut self, data: &[u8], time: Option<u64>, out: &mut dyn FnMut(&Frame)) -> Result<()> {
        let input = self.running.sample(data.len() as u32)?;
        // SAFETY: see `new`; the buffer has room for all the data.
        unsafe {
            let fill = || {
                let buffer = input.GetBufferByIndex(0)?;
                let mut memory = std::ptr::null_mut();
                buffer.Lock(&mut memory, None, None)?;
                std::ptr::copy_nonoverlapping(data.as_ptr(), memory, data.len());
                buffer.Unlock()?;
                buffer.SetCurrentLength(data.len() as u32)?;
                // In units of 100 ns. Without a time, only the order matters.
                input.SetSampleTime(time.map_or(self.fed * 166_667, |t| (t / 100) as i64))
            };
            fill().map_err(text("the decoder's input"))?;
            self.fed += 1;
            let mut fed = self.transform.ProcessInput(0, &input, 0);
            if fed.as_ref().is_err_and(|e| e.code() == MF_E_NOTACCEPTING) {
                // Full: take its pictures first.
                self.take_pictures(time.is_some(), out)?;
                fed = self.transform.ProcessInput(0, &input, 0);
            }
            fed.map_err(text("the decoder refused the video"))?;
        }
        self.take_pictures(time.is_some(), out)
    }

    fn finish(&mut self, skip: bool, out: &mut dyn FnMut(&Frame)) {
        // SAFETY: see `new`.
        unsafe {
            if skip {
                let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            } else if self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0).is_ok() {
                let _ = self.take_pictures(true, out);
            }
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);
        }
    }

    fn take_pictures(&mut self, timed: bool, out: &mut dyn FnMut(&Frame)) -> Result<()> {
        let mut changes = 0;
        loop {
            // SAFETY: see `new`; the two owned fields of the C struct are taken back below.
            unsafe {
                let info = self.transform.GetOutputStreamInfo(0).map_err(text("the decoder's output"))?;
                let brings_own = info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32 != 0;
                let ours = match self.output.take() {
                    _ if brings_own => None,
                    Some(sample) => Some(sample),
                    None => Some(self.running.sample(info.cbSize.max((self.format.stride * self.format.height * 3 / 2) as u32))?),
                };
                let mut output = MFT_OUTPUT_DATA_BUFFER { dwStreamID: 0, pSample: ManuallyDrop::new(ours), dwStatus: 0, pEvents: ManuallyDrop::new(None) };
                let mut status = 0;
                let result = self.transform.ProcessOutput(0, std::slice::from_mut(&mut output), &mut status);
                let sample = ManuallyDrop::take(&mut output.pSample);
                drop(ManuallyDrop::take(&mut output.pEvents));
                match result {
                    Ok(()) => {
                        let Some(sample) = sample else { continue };
                        let time = sample.GetSampleTime().ok().filter(|_| timed).map(|t| t.max(0) as u64 * 100);
                        show(&sample, self.format, time, out)?;
                        if !brings_own {
                            self.output = Some(sample);
                        }
                    }
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => {
                        self.output = sample.filter(|_| !brings_own);
                        return Ok(());
                    }
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE && changes < 8 => {
                        changes += 1;
                        self.choose_output()?;
                    }
                    Err(e) => return Err(text("the decoder stopped")(e)),
                }
            }
        }
    }
}

/// Hands over the picture in a sample, from memory or from the graphics card.
///
/// # Safety
/// The sample is a decoder's finished NV12 picture in this format.
unsafe fn show(sample: &IMFSample, f: Format, time: Option<u64>, out: &mut dyn FnMut(&Frame)) -> Result<()> {
    let wrong = text("reading the picture");
    let buffer = sample.GetBufferByIndex(0).map_err(&wrong)?;
    let mut give = |memory: *mut u8, stride: usize, rows: usize, length: usize| {
        let all = std::slice::from_raw_parts(memory, length);
        let split = (stride * rows).min(length);
        let (width, height) = (f.visible.0.min(stride), f.visible.1.min(rows));
        out(&Frame { width, height, planes: [(&all[..split], stride), (&all[split..], stride), (&[], 0)], time });
    };
    let texture = buffer.cast::<IMFDXGIBuffer>().ok().and_then(|b| {
        let mut raw = std::ptr::null_mut();
        b.GetResource(&ID3D11Texture2D::IID, &mut raw).ok()?;
        (!raw.is_null()).then(|| ID3D11Texture2D::from_raw(raw))
    });
    let mut memory = std::ptr::null_mut();
    if let Some(texture) = texture {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        texture.GetDesc(&mut desc);
        let (buffer, mut pitch) = (buffer.cast::<IMF2DBuffer>().map_err(&wrong)?, 0i32);
        buffer.Lock2D(&mut memory, &mut pitch).map_err(&wrong)?;
        if pitch > 0 && !memory.is_null() {
            let (pitch, rows) = (pitch as usize, desc.Height as usize);
            give(memory, pitch, rows, pitch * (rows + rows / 2));
        }
        buffer.Unlock2D().map_err(&wrong)
    } else {
        let mut length = 0;
        buffer.Lock(&mut memory, None, Some(&mut length)).map_err(&wrong)?;
        if !memory.is_null() {
            give(memory, f.stride, f.height, length as usize);
        }
        buffer.Unlock().map_err(&wrong)
    }
}

/// The library an object's code is in.
fn file_of(transform: &IMFTransform) -> HSTRING {
    let (mut module, mut path) = (HMODULE::default(), [0u16; 1024]);
    // SAFETY: the address is the object's table of functions, which lies in its library.
    unsafe {
        let table = *transform.as_raw().cast::<*const u16>();
        let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
        let length = GetModuleHandleExW(flags, PCWSTR(table), &mut module).map_or(0, |()| GetModuleFileNameW(Some(module), &mut path));
        HSTRING::from_wide(&path[..length as usize])
    }
}

/// Whether a library is Microsoft's HEVC extension from the Store, or the one in some versions of Windows.
fn is_microsofts_hevc(file: &str) -> bool {
    let file = file.to_ascii_lowercase();
    file.contains(r"\windowsapps\microsoft.hevcvideoextension") || file.ends_with(r"\system32\hevcdecoder.dll")
}

/// Microsoft's HEVC extension has no fixed class ID for other programs: Media Foundation lists it.
fn hevc_extension(mf: &MediaFoundation) -> Result<IMFTransform> {
    let input = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_HEVC };
    let (mut list, mut count) = (std::ptr::null_mut::<Option<IMFActivate>>(), 0);
    let mut found = None;
    // SAFETY: on success, `list` holds `count` references, which are all taken over, and is then freed.
    unsafe {
        (mf.find)(MFT_CATEGORY_VIDEO_DECODER, MFT_ENUM_FLAG_SYNCMFT, &input, std::ptr::null(), &mut list, &mut count).ok().map_err(text("looking for an H.265 decoder"))?;
        for i in 0..count as usize {
            let Some(entry) = list.add(i).read() else { continue };
            if found.is_none() {
                found = entry.ActivateObject::<IMFTransform>().ok().filter(|t| is_microsofts_hevc(&file_of(t).to_string()));
            }
        }
        CoTaskMemFree(Some(list.cast()));
    }
    found.ok_or_else(|| "Microsoft's HEVC extension isn't installed".into())
}

/// The graphics card, ready for decoding video.
fn graphics_card(mf: &MediaFoundation) -> Result<IMFDXGIDeviceManager> {
    type CreateDevice =
        unsafe extern "system" fn(*mut c_void, i32, *mut c_void, u32, *const i32, u32, u32, *mut *mut c_void, *mut i32, *mut *mut c_void) -> HRESULT;
    let wrong = text("the graphics card");
    // SAFETY: D3D11CreateDevice has this signature (d3d11.h); the rest are plain COM calls.
    unsafe {
        let create: CreateDevice = std::mem::transmute(symbol(system_library("d3d11.dll")?, c"D3D11CreateDevice")?);
        let (mut device, mut context, none) = (std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
        let flags = D3D11_CREATE_DEVICE_VIDEO_SUPPORT.0 as u32;
        let result = create(none, D3D_DRIVER_TYPE_HARDWARE.0, none, flags, std::ptr::null(), 0, D3D11_SDK_VERSION, &mut device, std::ptr::null_mut(), &mut context);
        let device: ID3D11Device = created(result, device)?;
        let context: ID3D11DeviceContext = created(HRESULT(0), context)?;
        // The decoder uses the card from its own threads as well.
        let _ = context.cast::<ID3D11Multithread>().map_err(&wrong)?.SetMultithreadProtected(true);
        let (mut token, mut raw) = (0, std::ptr::null_mut());
        let manager: IMFDXGIDeviceManager = created((mf.device_manager)(&mut token, &mut raw), raw)?;
        manager.ResetDevice(&device, token).map_err(&wrong)?;
        Ok(manager)
    }
}

// ---------------------------------------------------------------- Cisco's OpenH264 (codec_api.h, its C interface)

#[repr(C)]
struct DecodingParam {
    file_name_restructed: *mut i8,
    cpu_load: c_uint,
    target_dq_layer: c_uchar,
    error_concealment: c_int,
    parse_only: bool,
    property_size: c_uint,
    bitstream_type: c_int,
}

#[repr(C)]
struct BufferInfo {
    status: c_int,
    in_time: u64,
    out_time: u64,
    width: c_int,
    height: c_int,
    format: c_int,
    stride: [c_int; 2],
    planes: [*mut c_uchar; 3],
}

type Handle = *const *const Methods;

#[repr(C)]
struct Methods {
    initialize: unsafe extern "C" fn(Handle, *const DecodingParam) -> c_long,
    uninitialize: unsafe extern "C" fn(Handle) -> c_long,
    decode_frame: *const c_void,
    decode_frame_no_delay: unsafe extern "C" fn(Handle, *const c_uchar, c_int, *mut *mut c_uchar, *mut BufferInfo) -> c_int,
    decode_frame_2: *const c_void,
    flush_frame: unsafe extern "C" fn(Handle, *mut *mut c_uchar, *mut BufferInfo) -> c_int,
}

pub struct Cisco {
    decoder: Handle,
    destroy: unsafe extern "C" fn(Handle),
    library: HMODULE,
}

// SAFETY: used by one thread at a time.
unsafe impl Send for Cisco {}

impl Cisco {
    fn new(file: &std::ffi::OsStr) -> Result<Self> {
        // SAFETY: Cisco's library, whose checksum LumaPort compared with the one Cisco publishes; its
        // functions have the signatures of codec_api.h.
        unsafe {
            let library = LoadLibraryExW(&HSTRING::from(file), None, LOAD_WITH_ALTERED_SEARCH_PATH).map_err(text("OpenH264"))?;
            let start = || {
                let create: unsafe extern "C" fn(*mut Handle) -> c_long = std::mem::transmute(symbol(library, c"WelsCreateDecoder")?);
                let destroy: unsafe extern "C" fn(Handle) = std::mem::transmute(symbol(library, c"WelsDestroyDecoder")?);
                let mut decoder: Handle = std::ptr::null();
                if create(&mut decoder) != 0 || decoder.is_null() {
                    return Err("OpenH264 couldn't make a decoder".to_owned());
                }
                let param = DecodingParam {
                    file_name_restructed: std::ptr::null_mut(),
                    cpu_load: 0,
                    target_dq_layer: u8::MAX,
                    error_concealment: 2, // ERROR_CON_SLICE_COPY: hide what was lost
                    parse_only: false,
                    property_size: 8,
                    bitstream_type: 0, // VIDEO_BITSTREAM_AVC
                };
                if ((**decoder).initialize)(decoder, &param) != 0 {
                    destroy(decoder);
                    return Err("OpenH264 couldn't start".to_owned());
                }
                Ok(Self { decoder, destroy, library })
            };
            start().inspect_err(|_| drop(FreeLibrary(library)))
        }
    }

    fn version(&self) -> Option<String> {
        let mut v = [0 as c_uint; 4];
        // SAFETY: WelsGetCodecVersionEx fills four unsigned numbers.
        unsafe {
            let get: unsafe extern "C" fn(*mut c_uint) = std::mem::transmute(symbol(self.library, c"WelsGetCodecVersionEx").ok()?);
            get(v.as_mut_ptr());
        }
        Some(format!("{}.{}.{}", v[0], v[1], v[2]))
    }

    fn decode(&mut self, data: &[u8], time: Option<u64>, out: &mut dyn FnMut(&Frame)) {
        let mut planes: [*mut c_uchar; 3] = [std::ptr::null_mut(); 3];
        // SAFETY: zero is "nothing yet" for this C struct. The planes stay valid until the next call
        // and have these sizes.
        unsafe {
            let mut info: BufferInfo = std::mem::zeroed();
            info.in_time = time.unwrap_or(0);
            ((**self.decoder).decode_frame_no_delay)(self.decoder, data.as_ptr(), data.len() as c_int, planes.as_mut_ptr(), &mut info);
            if info.status != 1 {
                // It keeps a picture back in case an earlier one follows. Devices send them in order.
                ((**self.decoder).flush_frame)(self.decoder, planes.as_mut_ptr(), &mut info);
            }
            let sizes = [info.width, info.height, info.stride[0], info.stride[1]].map(|v| v.max(0) as usize);
            let [width, height, step, half_step] = sizes;
            if info.status != 1 || planes.iter().any(|p| p.is_null()) || width == 0 || height == 0 || step < width || half_step < width.div_ceil(2) {
                return;
            }
            // The last row may be shorter than the step to the next one.
            let plane = |i: usize, step: usize, bytes: usize, rows: usize| (std::slice::from_raw_parts(planes[i], step * (rows - 1) + bytes), step);
            let half = (width.div_ceil(2), height.div_ceil(2));
            let planes = [plane(0, step, width, height), plane(1, half_step, half.0, half.1), plane(2, half_step, half.0, half.1)];
            out(&Frame { width, height, planes, time: time.map(|_| info.out_time) });
        }
    }
}

impl Drop for Cisco {
    fn drop(&mut self) {
        // SAFETY: ours, ended once and before its library goes.
        unsafe {
            ((**self.decoder).uninitialize)(self.decoder);
            (self.destroy)(self.decoder);
            let _ = FreeLibrary(self.library);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_laid_out_for_gstreamer() {
        // 6x3 of an 8-byte step: each row filled with its number.
        let y: Vec<u8> = (0..3u8).flat_map(|r| [r; 8]).collect();
        let uv: Vec<u8> = (10..12u8).flat_map(|r| [r; 8]).collect();
        let nv12 = Frame { width: 6, height: 3, planes: [(&y, 8), (&uv, 8), (&[], 0)], time: None };
        let mut out = vec![99; nv12.size()];
        assert!(nv12.is_nv12() && out.len() == 8 * 4 + 8 * 2 && nv12.copy_to(&mut out));
        assert_eq!((&out[16..22], &out[22..24], &out[32..38]), (&[2u8; 6][..], &[99u8; 2][..], &[10u8; 6][..]));
        assert!(!nv12.copy_to(&mut out[..40]));
        let i420 = Frame { width: 6, height: 2, planes: [(&y, 8), (&uv, 8), (&uv, 8)], time: None };
        let mut out = vec![99; i420.size()];
        assert!(!i420.is_nv12() && i420.copy_to(&mut out));
        assert_eq!((&out[16..19], out[19]), (&[10u8; 3][..], 99));
    }

    #[test]
    fn only_microsofts_hevc_counts() {
        assert!(is_microsofts_hevc(r"C:\Program Files\WindowsApps\Microsoft.HEVCVideoExtension_2.0.61931.0_x64__8wekyb3d8bbwe\x64\msh265dec.dll"));
        assert!(is_microsofts_hevc(r"C:\WINDOWS\System32\hevcdecoder.dll"));
        assert!(!is_microsofts_hevc(r"C:\Program Files\Codec Pack\hevcdecoder.dll") && !is_microsofts_hevc(""));
    }
}
