//! libgstlumaport.dll, a plugin for the GStreamer that comes with UxPlay. It adds two elements:
//! `lumaporth264dec` and `lumaporth265dec`, the decoders in decoder.rs. LumaPort puts it beside the other
//! plugins and tells UxPlay to use it (`-vd lumaporth264dec`; for H.265 UxPlay changes the number itself).
//! The environment says which decoder: `LUMAPORT_H264` and `LUMAPORT_H265` are "card", "processor" or,
//! for H.264, the path of Cisco's library.
//!
//! Only GStreamer's public, stable C interface is used, so the plugin fits every GStreamer 1.x.
#![cfg(windows)]

#[allow(dead_code)] // trying it out is for lumaport.exe
mod decoder;

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr::{null, null_mut};
use std::sync::{Mutex, MutexGuard};

use decoder::{Codec, Decoder, Frame};

type Ptr = *mut c_void;
type Chain = unsafe extern "C" fn(Ptr, Ptr, Ptr) -> c_int;
type OnEvent = unsafe extern "C" fn(Ptr, Ptr, Ptr) -> c_int;
type OnActivate = unsafe extern "C" fn(Ptr, Ptr, c_int, c_int) -> c_int;

#[link(name = "libgstreamer-1.0-0", kind = "raw-dylib")]
extern "C" {
    fn gst_element_get_type() -> usize;
    fn gst_element_register(plugin: Ptr, name: *const c_char, rank: u32, kind: usize) -> c_int;
    fn gst_element_class_set_static_metadata(class: Ptr, name: *const c_char, kind: *const c_char, text: *const c_char, author: *const c_char);
    fn gst_element_class_add_pad_template(class: Ptr, template: Ptr);
    fn gst_element_class_get_pad_template(class: Ptr, name: *const c_char) -> Ptr;
    fn gst_element_add_pad(element: Ptr, pad: Ptr) -> c_int;
    fn gst_element_get_static_pad(element: Ptr, name: *const c_char) -> Ptr;
    fn gst_element_message_full(element: Ptr, kind: c_int, domain: u32, code: c_int, text: Ptr, debug: Ptr, file: *const c_char, function: *const c_char, line: c_int);
    fn gst_stream_error_quark() -> u32;
    fn gst_pad_template_new(name: *const c_char, direction: c_int, presence: c_int, caps: Ptr) -> Ptr;
    fn gst_pad_new_from_template(template: Ptr, name: *const c_char) -> Ptr;
    fn gst_pad_set_chain_function_full(pad: Ptr, f: Chain, data: Ptr, free: Ptr);
    fn gst_pad_set_event_function_full(pad: Ptr, f: OnEvent, data: Ptr, free: Ptr);
    fn gst_pad_set_activatemode_function_full(pad: Ptr, f: OnActivate, data: Ptr, free: Ptr);
    fn gst_pad_push(pad: Ptr, buffer: Ptr) -> c_int;
    fn gst_pad_push_event(pad: Ptr, event: Ptr) -> c_int;
    fn gst_object_unref(object: Ptr);
    fn gst_mini_object_unref(object: Ptr);
    fn gst_caps_from_string(text: *const c_char) -> Ptr;
    fn gst_caps_get_structure(caps: Ptr, index: u32) -> Ptr;
    fn gst_caps_set_value(caps: Ptr, field: *const c_char, value: *const c_void);
    fn gst_structure_get_int(structure: Ptr, field: *const c_char, value: *mut c_int) -> c_int;
    fn gst_structure_get_value(structure: Ptr, field: *const c_char) -> *const c_void;
    fn gst_event_new_caps(caps: Ptr) -> Ptr;
    fn gst_event_parse_caps(event: Ptr, caps: *mut Ptr);
    fn gst_buffer_new_allocate(allocator: Ptr, size: usize, params: Ptr) -> Ptr;
    fn gst_buffer_map(buffer: Ptr, map: *mut Map, flags: c_int) -> c_int;
    fn gst_buffer_unmap(buffer: Ptr, map: *mut Map);
}

#[link(name = "libgobject-2.0-0", kind = "raw-dylib")]
extern "C" {
    fn g_type_query(kind: usize, query: *mut TypeQuery);
    fn g_type_register_static_simple(
        parent: usize,
        name: *const c_char,
        class_size: u32,
        class_init: unsafe extern "C" fn(Ptr, Ptr),
        instance_size: u32,
        init: unsafe extern "C" fn(Ptr, Ptr),
        flags: u32,
    ) -> usize;
    fn g_type_name_from_class(class: Ptr) -> *const c_char;
    fn g_object_set_data_full(object: Ptr, key: *const c_char, data: Ptr, free: unsafe extern "C" fn(Ptr));
    fn g_object_get_data(object: Ptr, key: *const c_char) -> Ptr;
}

#[link(name = "libglib-2.0-0", kind = "raw-dylib")]
extern "C" {
    fn g_strdup(text: *const c_char) -> Ptr;
}

#[repr(C)]
struct TypeQuery {
    kind: usize,
    name: *const c_char,
    class_size: u32,
    instance_size: u32,
}

/// GstMapInfo
#[repr(C)]
struct Map {
    memory: Ptr,
    flags: c_int,
    data: *mut u8,
    size: usize,
    max_size: usize,
    user: [Ptr; 4],
    reserved: [Ptr; 4],
}

/// The public start of GstBuffer, after its GstMiniObject (64 bytes).
#[repr(C)]
struct Buffer {
    object: [u64; 8],
    pool: Ptr,
    time: u64,
    decode_time: u64,
    duration: u64,
}

/// GstPluginDesc
#[repr(C)]
pub struct Description {
    major: c_int,
    minor: c_int,
    name: *const c_char,
    description: *const c_char,
    init: unsafe extern "C" fn(Ptr) -> c_int,
    version: *const c_char,
    license: *const c_char,
    source: *const c_char,
    package: *const c_char,
    origin: *const c_char,
    date: *const c_char,
    reserved: [Ptr; 4],
}

// SAFETY: it never changes.
unsafe impl Sync for Description {}

const NO_TIME: u64 = u64::MAX;
const ERROR: c_int = -5; // GST_FLOW_ERROR
const STREAM_START: i32 = 40;
const CAPS: i32 = 50;
const EOS: i32 = 110;
const FLUSH_STOP: i32 = 20;
const STATE: &CStr = c"lumaport-state";

static DESCRIPTION: Description = Description {
    major: 1,
    minor: 14,
    name: c"lumaport".as_ptr(),
    description: c"Video decoders of Windows, or Cisco's OpenH264".as_ptr(),
    init: register,
    version: c"1.0".as_ptr(),
    license: c"GPL".as_ptr(),
    source: c"lumaport".as_ptr(),
    package: c"LumaPort".as_ptr(),
    origin: c"https://github.com/Hojokaiser/lumaport".as_ptr(),
    date: null(),
    reserved: [null_mut(); 4],
};

/// What GStreamer looks for in the file, by the file's name.
#[no_mangle]
pub extern "C" fn gst_plugin_lumaport_get_desc() -> *const Description {
    &DESCRIPTION
}

unsafe extern "C" fn register(plugin: Ptr) -> c_int {
    let parent = gst_element_get_type();
    let mut size = TypeQuery { kind: 0, name: null(), class_size: 0, instance_size: 0 };
    g_type_query(parent, &mut size);
    let add = |element: &CStr, name: &CStr, init| {
        let kind = g_type_register_static_simple(parent, name.as_ptr(), size.class_size, init, size.instance_size, new_element, 0);
        kind != 0 && gst_element_register(plugin, element.as_ptr(), 0, kind) != 0
    };
    (add(c"lumaporth264dec", c"LumaPortH264Dec", h264_class) && add(c"lumaporth265dec", c"LumaPortH265Dec", h265_class)) as c_int
}

unsafe extern "C" fn h264_class(class: Ptr, _: Ptr) {
    describe(class, c"video/x-h264, stream-format=(string)byte-stream, alignment=(string)au");
}

unsafe extern "C" fn h265_class(class: Ptr, _: Ptr) {
    describe(class, c"video/x-h265, stream-format=(string)byte-stream, alignment=(string)au");
}

unsafe fn describe(class: Ptr, input: &CStr) {
    gst_element_class_set_static_metadata(
        class,
        c"LumaPort's video decoder".as_ptr(),
        c"Codec/Decoder/Video".as_ptr(),
        c"Decodes with Microsoft's own decoder, or Cisco's OpenH264".as_ptr(),
        c"Hojokaiser".as_ptr(),
    );
    let size = "width=(int)[1,8192], height=(int)[1,8192], framerate=(fraction)[0/1,2147483647/1]";
    let output = CString::new(format!("video/x-raw, format=(string){{NV12,I420}}, {size}")).expect("no NUL");
    for (name, direction, caps) in [(c"src", 1, output.as_c_str()), (c"sink", 2, input)] {
        gst_element_class_add_pad_template(class, gst_pad_template_new(name.as_ptr(), direction, 0, gst_caps_from_string(caps.as_ptr())));
    }
}

/// What one element knows.
struct State {
    codec: Codec,
    decoder: Option<Decoder>,
    /// The size the stream's description names.
    size: (u32, u32),
    /// The stream's description, with its colours and frame rate.
    input: Option<Object>,
    /// The size and layout of the pictures that were announced.
    announced: Option<(usize, usize, bool)>,
    /// What came before the first picture and has to follow its description.
    waiting: Vec<Object>,
}

/// A reference to one of GStreamer's events or descriptions.
struct Object(Ptr);

// SAFETY: GStreamer counts the references safely from any thread.
unsafe impl Send for Object {}

impl Object {
    fn take(self) -> Ptr {
        let p = self.0;
        std::mem::forget(self);
        p
    }
}

impl Drop for Object {
    fn drop(&mut self) {
        // SAFETY: the reference is ours.
        unsafe { gst_mini_object_unref(self.0) }
    }
}

impl State {
    fn forget(&mut self) {
        *self = State { codec: self.codec, decoder: None, size: (0, 0), input: None, announced: None, waiting: vec![] };
    }

    /// Makes what has to be sent for a picture: its description, if it is new, and the picture.
    unsafe fn add(&mut self, frame: &Frame, send: &mut Vec<Item>) {
        let kind = (frame.width, frame.height, frame.is_nv12());
        if self.announced != Some(kind) {
            self.announced = Some(kind);
            let format = if kind.2 { "NV12" } else { "I420" };
            let text = CString::new(format!("video/x-raw, format=(string){format}, width=(int){}, height=(int){}, framerate=(fraction)0/1", kind.0, kind.1)).expect("no NUL");
            let caps = gst_caps_from_string(text.as_ptr());
            if let Some(Object(event)) = &self.input {
                let structure = structure_of(*event);
                for field in [c"framerate", c"colorimetry", c"pixel-aspect-ratio", c"chroma-site"] {
                    let value = gst_structure_get_value(structure, field.as_ptr());
                    if !value.is_null() {
                        gst_caps_set_value(caps, field.as_ptr(), value);
                    }
                }
            }
            send.push(Item::Event(Object(gst_event_new_caps(caps))));
            gst_mini_object_unref(caps);
            send.extend(self.waiting.drain(..).map(Item::Event));
        }
        let buffer = gst_buffer_new_allocate(null_mut(), frame.size(), null_mut());
        if buffer.is_null() {
            return;
        }
        let buffer = Object(buffer);
        let Some(mut map) = Mapped::new(buffer.0, 2) else { return };
        let fits = frame.copy_to(map.bytes_mut());
        drop(map);
        if fits {
            (*buffer.0.cast::<Buffer>()).time = frame.time.unwrap_or(NO_TIME);
            send.push(Item::Picture(buffer));
        }
    }
}

enum Item {
    Event(Object),
    Picture(Object),
}

/// The fields of the description in a CAPS event, which owns them.
unsafe fn structure_of(event: Ptr) -> Ptr {
    let mut caps = null_mut();
    gst_event_parse_caps(event, &mut caps);
    gst_caps_get_structure(caps, 0)
}

struct Mapped(Ptr, Map);

impl Mapped {
    /// `flags`: 1 to read, 2 to write.
    unsafe fn new(buffer: Ptr, flags: c_int) -> Option<Mapped> {
        let mut map: Map = std::mem::zeroed();
        (gst_buffer_map(buffer, &mut map, flags) != 0).then_some(Mapped(buffer, map))
    }

    fn bytes_mut(&mut self) -> &mut [u8] {
        match self.1.size {
            0 => &mut [],
            // SAFETY: GStreamer keeps the memory until `gst_buffer_unmap`.
            size => unsafe { std::slice::from_raw_parts_mut(self.1.data, size) },
        }
    }

    fn bytes(&self) -> &[u8] {
        match self.1.size {
            0 => &[],
            // SAFETY: as above.
            size => unsafe { std::slice::from_raw_parts(self.1.data, size) },
        }
    }
}

impl Drop for Mapped {
    fn drop(&mut self) {
        // SAFETY: mapped once in `new`.
        unsafe { gst_buffer_unmap(self.0, &mut self.1) }
    }
}

unsafe extern "C" fn new_element(element: Ptr, class: Ptr) {
    let pad = |name: &CStr| gst_pad_new_from_template(gst_element_class_get_pad_template(class, name.as_ptr()), name.as_ptr());
    let sink = pad(c"sink");
    gst_pad_set_chain_function_full(sink, chain, null_mut(), null_mut());
    gst_pad_set_event_function_full(sink, event, null_mut(), null_mut());
    gst_pad_set_activatemode_function_full(sink, activate, null_mut(), null_mut());
    gst_element_add_pad(element, sink);
    gst_element_add_pad(element, pad(c"src"));
    let codec = if CStr::from_ptr(g_type_name_from_class(class)) == c"LumaPortH265Dec" { Codec::H265 } else { Codec::H264 };
    let state = State { codec, decoder: None, size: (0, 0), input: None, announced: None, waiting: vec![] };
    g_object_set_data_full(element, STATE.as_ptr(), Box::into_raw(Box::new(Mutex::new(state))).cast(), free_state);
}

unsafe extern "C" fn free_state(state: Ptr) {
    drop(Box::from_raw(state.cast::<Mutex<State>>()));
}

/// Not held while something is sent on: the next element may take its time.
unsafe fn state<'a>(element: Ptr) -> MutexGuard<'a, State> {
    let state = g_object_get_data(element, STATE.as_ptr()).cast::<Mutex<State>>();
    (*state).lock().unwrap_or_else(|e| e.into_inner())
}

unsafe fn send(element: Ptr, items: Vec<Item>) -> c_int {
    let mut result = 0;
    if items.is_empty() {
        return result;
    }
    let out = gst_element_get_static_pad(element, c"src".as_ptr());
    for item in items {
        match item {
            Item::Event(e) => drop(gst_pad_push_event(out, e.take())),
            Item::Picture(b) if result == 0 => result = gst_pad_push(out, b.take()),
            Item::Picture(_) => {}
        }
    }
    gst_object_unref(out);
    result
}

/// The pipeline stops: the decoder and its memory go at once, not when the next device comes.
unsafe extern "C" fn activate(_pad: Ptr, element: Ptr, _mode: c_int, active: c_int) -> c_int {
    if active == 0 {
        state(element).forget();
    }
    1
}

unsafe extern "C" fn event(_pad: Ptr, element: Ptr, event: Ptr) -> c_int {
    let owned = Object(event);
    // GstEvent's type follows its GstMiniObject.
    let kind = *event.cast::<u8>().add(64).cast::<i32>() >> 8;
    let mut items = vec![];
    {
        let mut s = state(element);
        match kind {
            STREAM_START => s.forget(),
            CAPS => {
                let structure = structure_of(event);
                let (mut w, mut h) = (0, 0);
                gst_structure_get_int(structure, c"width".as_ptr(), &mut w);
                gst_structure_get_int(structure, c"height".as_ptr(), &mut h);
                s.size = (w.max(0) as u32, h.max(0) as u32);
                s.input = Some(owned);
                // The next picture is announced again, with these colours.
                s.announced = None;
                return 1;
            }
            FLUSH_STOP => {
                if let Some(d) = &mut s.decoder {
                    d.finish(true, &mut |_| {});
                }
            }
            EOS => {
                if let Some(mut d) = s.decoder.take() {
                    d.finish(false, &mut |f| s.add(f, &mut items));
                }
                items.extend(s.waiting.drain(..).map(Item::Event));
            }
            // What describes the stream has to come after the pictures' description.
            _ if kind > CAPS && s.announced.is_none() => {
                s.waiting.push(owned);
                return 1;
            }
            _ => {}
        }
    }
    items.push(Item::Event(owned));
    send(element, items);
    1
}

unsafe extern "C" fn chain(_pad: Ptr, element: Ptr, buffer: Ptr) -> c_int {
    let buffer = Object(buffer);
    let mut items = vec![];
    let result = {
        let mut guard = state(element);
        let codec = guard.codec;
        decode(&mut guard, &buffer, &mut items).map_err(|e| (codec, e))
    };
    if let Err((codec, e)) = result {
        // LumaPort looks for this line, see src/uxplay.rs.
        eprintln!("LumaPort: the H.26{} decoder failed: {e}", if codec == Codec::H264 { 4 } else { 5 });
        let text = CString::new(e).unwrap_or_default();
        let message = g_strdup(c"The video decoder failed.".as_ptr());
        // GST_MESSAGE_ERROR, GST_STREAM_ERROR_DECODE
        gst_element_message_full(element, 2, gst_stream_error_quark(), 7, message, g_strdup(text.as_ptr()), c"lumaport".as_ptr(), c"chain".as_ptr(), 0);
        return ERROR;
    }
    send(element, items)
}

unsafe fn decode(s: &mut State, buffer: &Object, items: &mut Vec<Item>) -> decoder::Result<()> {
    let Some(data) = Mapped::new(buffer.0, 1) else { return Ok(()) };
    let time = Some((*buffer.0.cast::<Buffer>()).time).filter(|&t| t != NO_TIME);
    let how = std::env::var_os(if s.codec == Codec::H264 { "LUMAPORT_H264" } else { "LUMAPORT_H265" }).unwrap_or_else(|| "processor".into());
    let mut decoder = match s.decoder.take() {
        Some(d) => d,
        None => start(s.codec, &how, s.size)?,
    };
    if let Err(e) = decoder.decode(data.bytes(), time, &mut |f| s.add(f, items)) {
        if how != "card" {
            return Err(e);
        }
        // The next whole picture comes soon: go on without the graphics card.
        eprintln!("LumaPort's decoder goes on without the graphics card: {e}");
        std::env::set_var(if s.codec == Codec::H264 { "LUMAPORT_H264" } else { "LUMAPORT_H265" }, "processor");
        decoder = start(s.codec, "processor".as_ref(), s.size)?;
        decoder.decode(data.bytes(), time, &mut |f| s.add(f, items))?;
    }
    s.decoder = Some(decoder);
    Ok(())
}

fn start(codec: Codec, how: &std::ffi::OsStr, size: (u32, u32)) -> decoder::Result<Decoder> {
    match Decoder::new(codec, how, size) {
        Err(e) if how == "card" => {
            eprintln!("LumaPort's decoder starts without the graphics card: {e}");
            Decoder::new(codec, "processor".as_ref(), size)
        }
        decoder => decoder,
    }
}
