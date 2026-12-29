//! PipeWire, opened when screen capture starts rather than linked in, so
//! Kagaz starts on a computer without it. Only what capture needs: a
//! thread loop, a connection, one video stream, and the format offer and
//! answer, written and read by hand. Struct layouts and numbers follow
//! PipeWire's own headers (MIT).

use std::ffi::{c_char, c_int, c_void};
use std::os::fd::{BorrowedFd, IntoRawFd, OwnedFd};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr::null_mut;
use std::sync::OnceLock;

type Ptr = *mut c_void;

/// The functions Kagaz takes from libpipewire.
struct Lib {
    thread_loop_new: unsafe extern "C" fn(*const c_char, *const c_void) -> Ptr,
    thread_loop_destroy: unsafe extern "C" fn(Ptr),
    thread_loop_get_loop: unsafe extern "C" fn(Ptr) -> Ptr,
    thread_loop_start: unsafe extern "C" fn(Ptr) -> c_int,
    thread_loop_stop: unsafe extern "C" fn(Ptr),
    thread_loop_lock: unsafe extern "C" fn(Ptr),
    thread_loop_unlock: unsafe extern "C" fn(Ptr),
    context_new: unsafe extern "C" fn(Ptr, Ptr, usize) -> Ptr,
    context_destroy: unsafe extern "C" fn(Ptr),
    context_connect: unsafe extern "C" fn(Ptr, Ptr, usize) -> Ptr,
    context_connect_fd: unsafe extern "C" fn(Ptr, c_int, Ptr, usize) -> Ptr,
    core_disconnect: unsafe extern "C" fn(Ptr) -> c_int,
    properties_new_string: unsafe extern "C" fn(*const c_char) -> Ptr,
    stream_new: unsafe extern "C" fn(Ptr, *const c_char, Ptr) -> Ptr,
    stream_add_listener: unsafe extern "C" fn(Ptr, *mut Hook, *const StreamEvents, Ptr),
    stream_connect: unsafe extern "C" fn(Ptr, u32, u32, u32, *mut *const c_void, u32) -> c_int,
    stream_dequeue_buffer: unsafe extern "C" fn(Ptr) -> *mut PwBuffer,
    stream_queue_buffer: unsafe extern "C" fn(Ptr, *mut PwBuffer) -> c_int,
    stream_update_params: unsafe extern "C" fn(Ptr, *mut *const c_void, u32) -> c_int,
    stream_destroy: unsafe extern "C" fn(Ptr),
    context_load_module: unsafe extern "C" fn(Ptr, *const c_char, *const c_char, Ptr) -> Ptr,
    get_library_version: unsafe extern "C" fn() -> *const c_char,
}

static LIB: OnceLock<Result<Lib, String>> = OnceLock::new();

/// Whether PipeWire's library is here to open.
pub(crate) fn loads() -> bool {
    lib().is_ok()
}

/// Whether it is one Kagaz can be a source of sound for (1.0 or later).
pub(crate) fn loads_source() -> bool {
    lib().is_ok_and(|l| {
        // SAFETY: a nul-ended string of the library's own, there for good.
        let v = unsafe { std::ffi::CStr::from_ptr((l.get_library_version)()) };
        v.to_str().ok().and_then(|v| v.split('.').next()?.parse::<u32>().ok()).is_some_and(|major| major >= 1)
    })
}

/// PipeWire's library, opened the first time it is wanted and kept open.
fn lib() -> Result<&'static Lib, String> {
    LIB.get_or_init(load).as_ref().map_err(Clone::clone)
}

// Each symbol takes the type of the field it fills.
#[allow(clippy::missing_transmute_annotations)]
fn load() -> Result<Lib, String> {
    // SAFETY: plain dlopen/dlsym with nul-ended names. Each symbol is cast
    // to the signature its header gives; the library is never closed.
    unsafe {
        let h = libc::dlopen(c"libpipewire-0.3.so.0".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        if h.is_null() {
            return Err("screen capture needs PipeWire, which this computer does not have".into());
        }
        macro_rules! f {
            ($name:literal) => {{
                let p = libc::dlsym(h, concat!($name, "\0").as_ptr().cast());
                if p.is_null() {
                    return Err(format!("this computer's PipeWire is too old for screen capture (it has no {})", $name));
                }
                std::mem::transmute::<*mut c_void, _>(p)
            }};
        }
        let init: unsafe extern "C" fn(*mut c_int, *mut c_void) = f!("pw_init");
        let lib = Lib {
            thread_loop_new: f!("pw_thread_loop_new"),
            thread_loop_destroy: f!("pw_thread_loop_destroy"),
            thread_loop_get_loop: f!("pw_thread_loop_get_loop"),
            thread_loop_start: f!("pw_thread_loop_start"),
            thread_loop_stop: f!("pw_thread_loop_stop"),
            thread_loop_lock: f!("pw_thread_loop_lock"),
            thread_loop_unlock: f!("pw_thread_loop_unlock"),
            context_new: f!("pw_context_new"),
            context_destroy: f!("pw_context_destroy"),
            context_connect: f!("pw_context_connect"),
            context_connect_fd: f!("pw_context_connect_fd"),
            core_disconnect: f!("pw_core_disconnect"),
            properties_new_string: f!("pw_properties_new_string"),
            stream_new: f!("pw_stream_new"),
            stream_add_listener: f!("pw_stream_add_listener"),
            stream_connect: f!("pw_stream_connect"),
            stream_dequeue_buffer: f!("pw_stream_dequeue_buffer"),
            stream_queue_buffer: f!("pw_stream_queue_buffer"),
            stream_update_params: f!("pw_stream_update_params"),
            stream_destroy: f!("pw_stream_destroy"),
            context_load_module: f!("pw_context_load_module"),
            get_library_version: f!("pw_get_library_version"),
        };
        init(null_mut(), null_mut());
        Ok(lib)
    }
}

/// `struct spa_hook`: list links, callbacks, removed, priv. PipeWire fills
/// it; it starts zeroed and must not move while the listener lives.
#[repr(C)]
struct Hook([Ptr; 6]);

/// `struct pw_stream_events`, version 2.
#[repr(C)]
struct StreamEvents {
    version: u32,
    destroy: Option<unsafe extern "C" fn(Ptr)>,
    state_changed: Option<unsafe extern "C" fn(Ptr, c_int, c_int, *const c_char)>,
    control_info: Option<unsafe extern "C" fn(Ptr, u32, *const c_void)>,
    io_changed: Option<unsafe extern "C" fn(Ptr, u32, Ptr, u32)>,
    param_changed: Option<unsafe extern "C" fn(Ptr, u32, *const c_void)>,
    add_buffer: Option<unsafe extern "C" fn(Ptr, *mut PwBuffer)>,
    remove_buffer: Option<unsafe extern "C" fn(Ptr, *mut PwBuffer)>,
    process: Option<unsafe extern "C" fn(Ptr)>,
    drained: Option<unsafe extern "C" fn(Ptr)>,
    command: Option<unsafe extern "C" fn(Ptr, *const c_void)>,
    trigger_done: Option<unsafe extern "C" fn(Ptr)>,
}

static EVENTS: StreamEvents = StreamEvents {
    version: 2,
    destroy: None,
    state_changed: None,
    control_info: None,
    io_changed: None,
    param_changed: Some(on_param_changed),
    add_buffer: None,
    remove_buffer: None,
    process: Some(on_process),
    drained: None,
    command: None,
    trigger_done: None,
};

/// The same for a stream that gives sound out.
static SOURCE_EVENTS: StreamEvents = StreamEvents { param_changed: None, process: Some(on_fill), ..EVENTS };

/// The start of `struct pw_buffer` (only read, never made here).
#[repr(C)]
struct PwBuffer {
    buffer: *mut SpaBuffer,
    user_data: Ptr,
    size: u64,
    /// How many frames are asked for (PipeWire 0.3.50 and later; read only
    /// by a source of sound, for which `loads_source` asks that).
    requested: u64,
}

#[repr(C)]
struct SpaBuffer {
    n_metas: u32,
    n_datas: u32,
    metas: Ptr,
    datas: *mut SpaData,
}

#[repr(C)]
struct SpaData {
    kind: u32,
    flags: u32,
    fd: i64,
    mapoffset: u32,
    maxsize: u32,
    data: Ptr,
    chunk: *mut SpaChunk,
}

#[repr(C)]
struct SpaChunk {
    offset: u32,
    size: u32,
    stride: i32,
    flags: i32,
}

const DIRECTION_INPUT: u32 = 0;
const DIRECTION_OUTPUT: u32 = 1;
const FLAG_AUTOCONNECT: u32 = 1 << 0;
const FLAG_MAP_BUFFERS: u32 = 1 << 2;

// Pod types (spa/utils/type.h).
const TYPE_ID: u32 = 3;
const TYPE_INT: u32 = 4;
const TYPE_LONG: u32 = 5;
const TYPE_RECTANGLE: u32 = 10;
const TYPE_FRACTION: u32 = 11;
const TYPE_ARRAY: u32 = 13;
const TYPE_OBJECT: u32 = 15;
const TYPE_CHOICE: u32 = 19;
const OBJECT_FORMAT: u32 = 0x40003;
const OBJECT_PARAM_BUFFERS: u32 = 0x40004;
// Param ids (spa/param/param.h) and the Buffers keys (spa/param/buffers.h).
const PARAM_ENUM_FORMAT: u32 = 3;
const PARAM_FORMAT: u32 = 4;
const PARAM_BUFFERS: u32 = 5;
const BUFFERS_DATA_TYPE: u32 = 6;
// How a buffer's memory comes (spa/buffer/buffer.h).
const DATA_MEM_PTR: u32 = 1;
const DATA_MEM_FD: u32 = 2;
const DATA_DMA_BUF: u32 = 3;
// Format keys (spa/param/format.h) and their values.
const FORMAT_MEDIA_TYPE: u32 = 1;
const FORMAT_MEDIA_SUBTYPE: u32 = 2;
const FORMAT_VIDEO_FORMAT: u32 = 0x20001;
const FORMAT_VIDEO_MODIFIER: u32 = 0x20002;
const FORMAT_VIDEO_SIZE: u32 = 0x20003;
const FORMAT_VIDEO_FRAMERATE: u32 = 0x20004;
const MEDIA_TYPE_AUDIO: u32 = 1;
const MEDIA_TYPE_VIDEO: u32 = 2;
// Audio format keys (spa/param/format.h) and values (spa/param/audio/raw.h).
const FORMAT_AUDIO_FORMAT: u32 = 0x10001;
const FORMAT_AUDIO_RATE: u32 = 0x10003;
const FORMAT_AUDIO_CHANNELS: u32 = 0x10004;
const FORMAT_AUDIO_POSITION: u32 = 0x10005;
const AUDIO_S16_LE: u32 = 0x103;
const CHANNEL_FL: u32 = 3;
const CHANNEL_FR: u32 = 4;
/// Any node: a stream that others connect to names none.
const ID_ANY: u32 = 0xffff_ffff;
const MEDIA_SUBTYPE_RAW: u32 = 1;
// Choices and property flags (spa/pod/pod.h).
const CHOICE_RANGE: u32 = 1;
const CHOICE_ENUM: u32 = 3;
const PROP_MANDATORY: u32 = 1 << 3;
const PROP_DONT_FIXATE: u32 = 1 << 4;
/// Graphics memory laid out row after row (drm_fourcc.h).
pub const MODIFIER_LINEAR: u64 = 0;

// Video formats (spa/param/video/raw.h).
pub const RGBX: u32 = 7;
pub const BGRX: u32 = 8;
pub const RGBA: u32 = 11;
pub const BGRA: u32 = 12;

/// A pod: body size in bytes, type, body, padded to eight bytes.
fn pod(kind: u32, body: &[u32]) -> Vec<u32> {
    let mut p = vec![(body.len() * 4) as u32, kind];
    p.extend_from_slice(body);
    if p.len() % 2 == 1 {
        p.push(0);
    }
    p
}

/// A choice pod: how to choose, then values of one type, `each` words long,
/// packed one after another (the first is the default).
fn choice(how: u32, kind: u32, each: usize, values: &[u32]) -> Vec<u32> {
    let mut body = vec![how, 0, (each * 4) as u32, kind];
    body.extend_from_slice(values);
    pod(TYPE_CHOICE, &body)
}

/// What Kagaz asks for: raw video in a four-byte RGB layout; any size up
/// to 8192x8192 (1920x1080 preferred) or exactly `size`; up to 1000
/// pictures a second (60 preferred). Words in this machine's byte order.
pub fn video_offer(size: Option<(u32, u32)>) -> Vec<u32> {
    offer(choice(CHOICE_ENUM, TYPE_ID, 1, &[BGRX, BGRX, RGBX, BGRA, RGBA]), None, size)
}

/// The same in graphics memory (DMA-BUF), one layout at a time, laid out
/// row after row. GNOME times these by the screen's own refresh, so all of
/// them arrive (through shared memory about a third are dropped).
pub fn gpu_offer(format: u32, size: Option<(u32, u32)>) -> Vec<u32> {
    let [lo, hi] = [MODIFIER_LINEAR as u32, (MODIFIER_LINEAR >> 32) as u32];
    let words = if cfg!(target_endian = "little") { [lo, hi] } else { [hi, lo] };
    let modifiers = choice(CHOICE_ENUM, TYPE_LONG, 2, &[words[0], words[1], words[0], words[1]]);
    offer(pod(TYPE_ID, &[format]), Some(modifiers), size)
}

fn offer(formats: Vec<u32>, modifiers: Option<Vec<u32>>, size: Option<(u32, u32)>) -> Vec<u32> {
    let mut body = vec![OBJECT_FORMAT, PARAM_ENUM_FORMAT];
    let mut prop = |key: u32, flags: u32, value: Vec<u32>| {
        body.extend_from_slice(&[key, flags]);
        body.extend(value);
    };
    prop(FORMAT_MEDIA_TYPE, 0, pod(TYPE_ID, &[MEDIA_TYPE_VIDEO]));
    prop(FORMAT_MEDIA_SUBTYPE, 0, pod(TYPE_ID, &[MEDIA_SUBTYPE_RAW]));
    prop(FORMAT_VIDEO_FORMAT, 0, formats);
    if let Some(m) = modifiers {
        prop(FORMAT_VIDEO_MODIFIER, PROP_MANDATORY | PROP_DONT_FIXATE, m);
    }
    prop(
        FORMAT_VIDEO_SIZE,
        0,
        match size {
            Some((w, h)) => pod(TYPE_RECTANGLE, &[w, h]),
            None => choice(CHOICE_RANGE, TYPE_RECTANGLE, 2, &[1920, 1080, 1, 1, 8192, 8192]),
        },
    );
    prop(FORMAT_VIDEO_FRAMERATE, 0, choice(CHOICE_RANGE, TYPE_FRACTION, 2, &[60, 1, 0, 1, 1000, 1]));
    pod(TYPE_OBJECT, &body)
}

/// Sound as Kagaz takes it: 16-bit, 48 kHz, stereo, interleaved
/// (PipeWire converts whatever the apps play).
pub fn sound_offer() -> Vec<u32> {
    let mut body = vec![OBJECT_FORMAT, PARAM_ENUM_FORMAT];
    let mut prop = |key: u32, value: Vec<u32>| {
        body.extend_from_slice(&[key, 0]);
        body.extend(value);
    };
    prop(FORMAT_MEDIA_TYPE, pod(TYPE_ID, &[MEDIA_TYPE_AUDIO]));
    prop(FORMAT_MEDIA_SUBTYPE, pod(TYPE_ID, &[MEDIA_SUBTYPE_RAW]));
    prop(FORMAT_AUDIO_FORMAT, pod(TYPE_ID, &[AUDIO_S16_LE]));
    prop(FORMAT_AUDIO_RATE, pod(TYPE_INT, &[48_000]));
    prop(FORMAT_AUDIO_CHANNELS, pod(TYPE_INT, &[2]));
    prop(FORMAT_AUDIO_POSITION, pod(TYPE_ARRAY, &[4, TYPE_ID, CHANNEL_FL, CHANNEL_FR]));
    pod(TYPE_OBJECT, &body)
}

/// A value for PipeWire's property strings, quoted, so that a TV's name
/// with brackets, spaces or quotes stays one value.
fn quoted(v: &str) -> String {
    let mut q = String::from("\"");
    for c in v.chars().filter(|c| !c.is_control()) {
        if c == '"' || c == '\\' {
            q.push('\\');
        }
        q.push(c);
    }
    q.push('"');
    q
}

/// The format both sides settled on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoFormat {
    /// One of [`RGBX`], [`BGRX`], [`RGBA`], [`BGRA`], or another layout.
    pub format: u32,
    pub width: u32,
    pub height: u32,
    /// Set when the pictures come in graphics memory: how it is laid out.
    pub modifier: Option<u64>,
}

/// Reads the video format and size out of a Format pod. A value may come
/// as a choice; then its first (preferred) value counts.
pub fn video_format(pod: &[u8]) -> Option<VideoFormat> {
    let word = |b: &[u8], at: usize| b.get(at..at + 4).map(|w| u32::from_ne_bytes(w.try_into().unwrap()));
    let size = word(pod, 0)? as usize;
    if word(pod, 4)? != TYPE_OBJECT || word(pod, 8)? != OBJECT_FORMAT {
        return None;
    }
    let pod = pod.get(..8 + size)?;
    let (mut format, mut dims, mut modifier) = (None, None, None);
    // Properties: key, flags, then the value pod.
    let mut at = 16;
    while at + 16 <= pod.len() {
        let key = word(pod, at)?;
        let len = word(pod, at + 8)? as usize;
        let mut kind = word(pod, at + 12)?;
        let mut value = pod.get(at + 16..at + 16 + len)?;
        if kind == TYPE_CHOICE {
            // How, flags, then the values' own size and type.
            let each = word(value, 8)? as usize;
            kind = word(value, 12)?;
            value = value.get(16..16 + each)?;
        }
        match (key, kind) {
            (FORMAT_VIDEO_FORMAT, TYPE_ID) => format = word(value, 0),
            (FORMAT_VIDEO_SIZE, TYPE_RECTANGLE) => dims = word(value, 0).zip(word(value, 4)),
            (FORMAT_VIDEO_MODIFIER, TYPE_LONG) => {
                modifier = value.get(..8).map(|b| u64::from_ne_bytes(b.try_into().unwrap()))
            }
            _ => {}
        }
        at += 16 + len.div_ceil(8) * 8;
    }
    let (width, height) = dims?;
    Some(VideoFormat { format: format?, width, height, modifier })
}

/// A picture as it lies in PipeWire's buffer.
pub enum Frame<'a> {
    /// In memory Kagaz can read: `bytes` is all the mapped memory; the
    /// picture starts at `offset`.
    Memory { bytes: &'a [u8], offset: usize, size: usize, stride: i32 },
    /// In graphics memory, reached through the descriptor (good only
    /// during the call; keep a duplicate).
    Gpu { fd: BorrowedFd<'a>, offset: u32, stride: u32 },
}

/// The Buffers answer: which kind of memory Kagaz takes.
fn buffers_param(gpu: bool) -> Vec<u32> {
    let types = if gpu { 1 << DATA_DMA_BUF } else { (1 << DATA_MEM_PTR) | (1 << DATA_MEM_FD) };
    let mut body = vec![OBJECT_PARAM_BUFFERS, PARAM_BUFFERS, BUFFERS_DATA_TYPE, 0];
    body.extend(pod(TYPE_INT, &[types]));
    pod(TYPE_OBJECT, &body)
}

/// Pods are read in place, so they go to PipeWire on 8-byte boundaries.
fn aligned(words: &[u32]) -> Vec<u64> {
    let mut out = vec![0u64; words.len().div_ceil(2)];
    // SAFETY: `out` holds at least as many bytes as `words`.
    unsafe { std::ptr::copy_nonoverlapping(words.as_ptr(), out.as_mut_ptr() as *mut u32, words.len()) };
    out
}

/// What the stream's events reach; lives in a box the stream points at.
struct Callbacks {
    lib: &'static Lib,
    stream: Ptr,
    format: Box<dyn FnMut(VideoFormat) + Send>,
    frame: Box<dyn FnMut(Frame<'_>) + Send>,
    fill: Box<dyn FnMut(&mut [i16]) + Send>,
}

unsafe extern "C" fn on_param_changed(data: Ptr, id: u32, param: *const c_void) {
    if param.is_null() || id != PARAM_FORMAT {
        return;
    }
    // SAFETY: `data` is the Callbacks box given with the listener; `param`
    // is a whole pod whose first word is its body size.
    let (cb, pod) = unsafe {
        let size = *(param as *const u32) as usize;
        (&mut *(data as *mut Callbacks), std::slice::from_raw_parts(param as *const u8, 8 + size))
    };
    if let Some(f) = video_format(pod) {
        // Say which memory is wanted: graphics memory only when that was
        // settled on (its layout comes with the format).
        let p = aligned(&buffers_param(f.modifier.is_some()));
        let mut params = [p.as_ptr() as *const c_void];
        // SAFETY: called on PipeWire's thread, inside its event, with a
        // whole pod that lives through the call.
        unsafe { (cb.lib.stream_update_params)(cb.stream, params.as_mut_ptr(), 1) };
        let _ = catch_unwind(AssertUnwindSafe(|| (cb.format)(f)));
    }
}

unsafe extern "C" fn on_process(data: Ptr) {
    // SAFETY: as above; the buffer's pointers come from PipeWire and stay
    // good until it is queued back, which is the last thing done here.
    unsafe {
        let cb = &mut *(data as *mut Callbacks);
        let b = (cb.lib.stream_dequeue_buffer)(cb.stream);
        if b.is_null() {
            return;
        }
        let sb = (*b).buffer;
        if !sb.is_null() && (*sb).n_datas > 0 && !(*sb).datas.is_null() {
            let d = &*(*sb).datas;
            if !d.chunk.is_null() {
                let c = &*d.chunk;
                let frame = if d.kind == DATA_DMA_BUF && d.fd >= 0 {
                    // An empty chunk: the picture did not change.
                    (c.size > 0).then(|| Frame::Gpu {
                        fd: BorrowedFd::borrow_raw(d.fd as c_int),
                        offset: c.offset,
                        stride: c.stride.max(0) as u32,
                    })
                } else if !d.data.is_null() {
                    Some(Frame::Memory {
                        bytes: std::slice::from_raw_parts(d.data as *const u8, d.maxsize as usize),
                        offset: c.offset as usize,
                        size: c.size as usize,
                        stride: c.stride,
                    })
                } else {
                    None
                };
                if let Some(frame) = frame {
                    let _ = catch_unwind(AssertUnwindSafe(|| (cb.frame)(frame)));
                }
            }
        }
        (cb.lib.stream_queue_buffer)(cb.stream, b);
    }
}

/// PipeWire asks a source of sound for more.
unsafe extern "C" fn on_fill(data: Ptr) {
    // SAFETY: as in `on_process`; what is written stays within the buffer's
    // own size, and the chunk says how much of it is sound.
    unsafe {
        let cb = &mut *(data as *mut Callbacks);
        let b = (cb.lib.stream_dequeue_buffer)(cb.stream);
        if b.is_null() {
            return;
        }
        let sb = (*b).buffer;
        if !sb.is_null() && (*sb).n_datas > 0 && !(*sb).datas.is_null() {
            let d = &*(*sb).datas;
            if !d.data.is_null() && !d.chunk.is_null() {
                let room = d.maxsize as usize / 4;
                let frames = match (*b).requested as usize {
                    0 => room,
                    n => n.min(room),
                };
                let out = std::slice::from_raw_parts_mut(d.data as *mut i16, frames * 2);
                out.fill(0);
                let _ = catch_unwind(AssertUnwindSafe(|| (cb.fill)(out)));
                *d.chunk = SpaChunk { offset: 0, size: frames as u32 * 4, stride: 4, flags: 0 };
            }
        }
        (cb.lib.stream_queue_buffer)(cb.stream, b);
    }
}

/// What a stream is: a screen's pictures taken in, a sound output of
/// Kagaz's own that apps play into, or a microphone of its own.
enum Kind {
    Video { fd: Option<OwnedFd>, node: u32, size: Option<(u32, u32)>, gpu: bool },
    SoundSink { name: String, description: String },
    SoundInput { name: String, group: Option<String> },
    SoundSource { name: String, description: String, group: String },
    /// What the computer plays, or what its microphone hears.
    SoundHeard { computer: bool },
}

/// A stream being taken in on PipeWire's own thread. Dropping it stops
/// the thread and closes the stream and connection (a sound output goes
/// from the system's list of outputs then, or when Kagaz ends).
pub struct VideoStream {
    lib: &'static Lib,
    thread_loop: Ptr,
    context: Ptr,
    core: Ptr,
    stream: Ptr,
    hook: Box<Hook>,
    callbacks: Box<Callbacks>,
}

// SAFETY: the pointers are used only when opening and in Drop, which stops
// PipeWire's thread before touching anything; the callbacks are Send.
unsafe impl Send for VideoStream {}

impl VideoStream {
    /// Connects over `fd` (from the portal), or to this session's PipeWire
    /// when `None`, and takes in `node`. `format` hears the settled format,
    /// `frame` each picture; both run on PipeWire's thread. `gpu`: offer to
    /// take pictures in graphics memory first.
    pub fn open(
        fd: Option<OwnedFd>,
        node: u32,
        size: Option<(u32, u32)>,
        gpu: bool,
        format: impl FnMut(VideoFormat) + Send + 'static,
        frame: impl FnMut(Frame<'_>) + Send + 'static,
    ) -> Result<VideoStream, String> {
        let lib = lib()?;
        let err = |what: &str| format!("PipeWire {what}: {}", std::io::Error::last_os_error());
        // SAFETY: each call follows its header; whatever was made so far is
        // undone by Drop on an early return.
        unsafe {
            let thread_loop = (lib.thread_loop_new)(c"kagaz-screen".as_ptr(), std::ptr::null());
            if thread_loop.is_null() {
                return Err(err("could not start"));
            }
            let mut s = VideoStream {
                lib,
                thread_loop,
                context: null_mut(),
                core: null_mut(),
                stream: null_mut(),
                hook: Box::new(Hook([null_mut(); 6])),
                callbacks: Box::new(Callbacks {
                    lib,
                    stream: null_mut(),
                    format: Box::new(format),
                    frame: Box::new(frame),
                    fill: Box::new(|_| {}),
                }),
            };
            s.context = (lib.context_new)((lib.thread_loop_get_loop)(thread_loop), null_mut(), 0);
            if s.context.is_null() {
                return Err(err("could not start"));
            }
            if (lib.thread_loop_start)(thread_loop) < 0 {
                return Err(err("could not start its thread"));
            }
            (lib.thread_loop_lock)(thread_loop);
            let r = s.connect(Kind::Video { fd, node, size, gpu });
            (lib.thread_loop_unlock)(thread_loop);
            r.map(|()| s)
        }
    }

    /// A sound output of Kagaz's own, listed by the system beside the
    /// speakers as `description`: whatever apps play into it comes to
    /// `sound` (16-bit, 48 kHz, stereo, interleaved), on PipeWire's thread.
    pub fn sound_sink(name: &str, description: &str, sound: impl FnMut(&[i16]) + Send + 'static) -> Result<VideoStream, String> {
        Self::sound(Kind::SoundSink { name: name.into(), description: description.into() }, sound)
    }

    /// An input of Kagaz's own that is in no list of the system's and that
    /// nothing is joined to by itself, the microphone neither: only the apps
    /// pointed at it by `name` play into it.
    pub fn sound_input(name: &str, sound: impl FnMut(&[i16]) + Send + 'static) -> Result<VideoStream, String> {
        Self::sound(Kind::SoundInput { name: name.into(), group: None }, sound)
    }

    /// The same, kept in time with the others of `group`.
    pub fn sound_input_in(group: &str, name: &str, sound: impl FnMut(&[i16]) + Send + 'static) -> Result<VideoStream, String> {
        Self::sound(Kind::SoundInput { name: name.into(), group: Some(group.into()) }, sound)
    }

    /// Listens to what the computer plays (`computer`), or to its
    /// microphone: whichever output or microphone the system uses, and the
    /// next one when that changes. The speakers go on as they were.
    pub fn sound_heard(computer: bool, sound: impl FnMut(&[i16]) + Send + 'static) -> Result<VideoStream, String> {
        Self::sound(Kind::SoundHeard { computer }, sound)
    }

    /// A microphone of Kagaz's own, listed by the system beside the real
    /// ones as `description`: `fill` gives the sound asked for (16-bit,
    /// 48 kHz, stereo, interleaved), on PipeWire's thread. It never becomes
    /// the system's own choice while there is another.
    pub fn sound_source(group: &str, name: &str, description: &str, fill: impl FnMut(&mut [i16]) + Send + 'static) -> Result<VideoStream, String> {
        Self::sound_stream(Kind::SoundSource { name: name.into(), description: description.into(), group: group.into() }, |_| {}, fill)
    }

    fn sound(kind: Kind, sound: impl FnMut(&[i16]) + Send + 'static) -> Result<VideoStream, String> {
        Self::sound_stream(kind, sound, |_| {})
    }

    fn sound_stream(kind: Kind, mut sound: impl FnMut(&[i16]) + Send + 'static, fill: impl FnMut(&mut [i16]) + Send + 'static) -> Result<VideoStream, String> {
        let lib = lib()?;
        let err = |what: &str| format!("PipeWire {what}: {}", std::io::Error::last_os_error());
        let frame = move |f: Frame<'_>| {
            if let Frame::Memory { bytes, offset, size, .. } = f {
                let Some(b) = bytes.get(offset..offset + size) else { return };
                let samples: Vec<i16> = b.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
                sound(&samples);
            }
        };
        // SAFETY: as in `open`.
        unsafe {
            let thread_loop = (lib.thread_loop_new)(c"kagaz-sound".as_ptr(), std::ptr::null());
            if thread_loop.is_null() {
                return Err(err("could not start"));
            }
            let mut s = VideoStream {
                lib,
                thread_loop,
                context: null_mut(),
                core: null_mut(),
                stream: null_mut(),
                hook: Box::new(Hook([null_mut(); 6])),
                callbacks: Box::new(Callbacks { lib, stream: null_mut(), format: Box::new(|_| {}), frame: Box::new(frame), fill: Box::new(fill) }),
            };
            s.context = (lib.context_new)((lib.thread_loop_get_loop)(thread_loop), null_mut(), 0);
            if s.context.is_null() {
                return Err(err("could not start"));
            }
            if (lib.thread_loop_start)(thread_loop) < 0 {
                return Err(err("could not start its thread"));
            }
            (lib.thread_loop_lock)(thread_loop);
            let r = s.connect(kind);
            (lib.thread_loop_unlock)(thread_loop);
            r.map(|()| s)
        }
    }

    /// Called with the loop locked.
    unsafe fn connect(&mut self, mut kind: Kind) -> Result<(), String> {
        let lib = self.lib;
        let fd = match &mut kind {
            Kind::Video { fd, .. } => fd.take(),
            Kind::SoundSink { .. } | Kind::SoundInput { .. } | Kind::SoundSource { .. } | Kind::SoundHeard { .. } => None,
        };
        // SAFETY: see `open`; the hook and callbacks are boxed, so they stay
        // put for as long as the stream.
        unsafe {
            self.core = match fd {
                // PipeWire takes the descriptor over.
                Some(fd) => (lib.context_connect_fd)(self.context, fd.into_raw_fd(), null_mut(), 0),
                None => (lib.context_connect)(self.context, null_mut(), 0),
            };
            if self.core.is_null() {
                return Err(format!("PipeWire could not be reached: {}", std::io::Error::last_os_error()));
            }
            let (props, stream_name) = match &kind {
                Kind::Video { .. } => ("media.type=Video media.category=Capture media.role=Screen".to_string(), c"kagaz-screen"),
                // 20 ms at a time, Opus's packet length.
                Kind::SoundSink { name, description } => (
                    format!(
                        "media.type=Audio media.category=Capture media.class=Audio/Sink node.name={} node.description={} node.latency=960/48000 audio.position=[ FL FR ]",
                        quoted(name),
                        quoted(description)
                    ),
                    c"kagaz-sound",
                ),
                // "Internal": not a recording app to the desktop, which would
                // show its microphone sign.
                Kind::SoundInput { name, group } => (
                    format!(
                        "media.type=Audio media.category=Capture media.class=Stream/Input/Audio/Internal node.name={} node.autoconnect=false state.restore-props=false state.restore-target=false node.latency=960/48000 audio.position=[ FL FR ]{}",
                        quoted(name),
                        group.as_ref().map(|g| format!(" node.group={}", quoted(g))).unwrap_or_default()
                    ),
                    c"kagaz-sound",
                ),
                Kind::SoundSource { name, description, group } => (
                    format!(
                        "media.type=Audio media.category=Playback media.class=Audio/Source node.name={} node.description={} node.group={} node.virtual=true priority.session=1 priority.driver=1 state.restore-props=false node.latency=960/48000 audio.position=[ FL FR ]",
                        quoted(name),
                        quoted(description),
                        quoted(group)
                    ),
                    c"kagaz-microphone",
                ),
                // The microphone shows the desktop's microphone sign, as it
                // should; the computer's own sound is no recording app's.
                Kind::SoundHeard { computer } => (
                    format!(
                        "media.type=Audio media.category=Capture node.name=kagaz-music application.name=Kagaz state.restore-props=false state.restore-target=false node.latency=960/48000 audio.position=[ FL FR ] {}",
                        if *computer { "media.class=Stream/Input/Audio/Internal stream.capture.sink=true" } else { "media.class=Stream/Input/Audio" }
                    ),
                    c"kagaz-music",
                ),
            };
            let props = std::ffi::CString::new(props).map_err(|_| "a name with a nul in it".to_string())?;
            let props = (lib.properties_new_string)(props.as_ptr());
            self.stream = (lib.stream_new)(self.core, stream_name.as_ptr(), props);
            if self.stream.is_null() {
                return Err(format!("PipeWire made no stream: {}", std::io::Error::last_os_error()));
            }
            self.callbacks.stream = self.stream;
            let data = &mut *self.callbacks as *mut Callbacks as Ptr;
            let source = matches!(kind, Kind::SoundSource { .. });
            (lib.stream_add_listener)(self.stream, &mut *self.hook, if source { &SOURCE_EVENTS } else { &EVENTS }, data);
            let mut offers: Vec<Vec<u64>> = Vec::new();
            let node = match &kind {
                Kind::Video { node, size, gpu, .. } => {
                    // Graphics memory first when wanted, in the layouts
                    // GNOME draws; then ordinary memory.
                    if *gpu {
                        for f in [BGRX, BGRA, RGBX, RGBA] {
                            offers.push(aligned(&gpu_offer(f, *size)));
                        }
                    }
                    offers.push(aligned(&video_offer(*size)));
                    *node
                }
                Kind::SoundSink { .. } | Kind::SoundInput { .. } | Kind::SoundSource { .. } | Kind::SoundHeard { .. } => {
                    offers.push(aligned(&sound_offer()));
                    ID_ANY
                }
            };
            let mut params: Vec<*const c_void> = offers.iter().map(|o| o.as_ptr() as *const c_void).collect();
            let by_itself = if matches!(kind, Kind::SoundInput { .. }) { 0 } else { FLAG_AUTOCONNECT };
            let r = (lib.stream_connect)(
                self.stream,
                if source { DIRECTION_OUTPUT } else { DIRECTION_INPUT },
                node,
                by_itself | FLAG_MAP_BUFFERS,
                params.as_mut_ptr(),
                params.len() as u32,
            );
            if r < 0 {
                return Err(format!("PipeWire refused the stream: {}", std::io::Error::from_raw_os_error(-r)));
            }
        }
        Ok(())
    }
}

/// PipeWire's own echo remover, run here: what the computer plays is taken
/// out of what a microphone hears. Its three streams are joined to nothing
/// by themselves but the one that listens to the computer's output, which
/// follows the system's choice of it. Dropping it ends all three.
pub struct EchoRemover {
    lib: &'static Lib,
    thread_loop: Ptr,
    context: Ptr,
}

// SAFETY: as for VideoStream.
unsafe impl Send for EchoRemover {}

impl EchoRemover {
    /// `heard`: the stream a microphone is to be joined to; `clean`: the one
    /// its sound comes out of; `played`: the one that listens to the output.
    /// `noise`: takes steady noise (a fan) out too.
    pub fn new(group: &str, heard: &str, clean: &str, played: &str, noise: bool) -> Result<EchoRemover, String> {
        let lib = lib()?;
        let err = |what: &str| format!("the echo remover {what}: {}", std::io::Error::last_os_error());
        let group = quoted(group);
        let args = format!(
            r#"{{ monitor.mode = true audio.rate = 48000 audio.channels = 2 audio.position = [ FL FR ]
                aec.args = {{ webrtc.gain_control = false webrtc.noise_suppression = {noise} }}
                capture.props = {{ node.name = {} node.description = "Kagaz" application.name = "Kagaz" node.group = {group} node.autoconnect = false state.restore-props = false state.restore-target = false }}
                source.props = {{ node.name = {} media.class = "Stream/Output/Audio/Internal" node.group = {group} node.autoconnect = false state.restore-props = false state.restore-target = false }}
                sink.props = {{ node.name = {} media.class = "Stream/Input/Audio/Internal" node.group = {group} state.restore-props = false state.restore-target = false }} }}"#,
            quoted(heard),
            quoted(clean),
            quoted(played)
        );
        let args = std::ffi::CString::new(args).map_err(|_| "a name with a nul in it".to_string())?;
        // SAFETY: each call follows its header; whatever was made so far is
        // undone by Drop on an early return.
        unsafe {
            let thread_loop = (lib.thread_loop_new)(c"kagaz-echo".as_ptr(), std::ptr::null());
            if thread_loop.is_null() {
                return Err(err("could not start"));
            }
            let mut e = EchoRemover { lib, thread_loop, context: null_mut() };
            e.context = (lib.context_new)((lib.thread_loop_get_loop)(thread_loop), null_mut(), 0);
            if e.context.is_null() || (lib.thread_loop_start)(thread_loop) < 0 {
                return Err(err("could not start"));
            }
            (lib.thread_loop_lock)(thread_loop);
            let module = (lib.context_load_module)(e.context, c"libpipewire-module-echo-cancel".as_ptr(), args.as_ptr(), null_mut());
            let failed = module.is_null().then(|| err("could not be loaded"));
            (lib.thread_loop_unlock)(thread_loop);
            failed.map_or(Ok(e), Err)
        }
    }
}

impl Drop for EchoRemover {
    fn drop(&mut self) {
        // SAFETY: as for VideoStream; the module goes with its context.
        unsafe {
            (self.lib.thread_loop_stop)(self.thread_loop);
            if !self.context.is_null() {
                (self.lib.context_destroy)(self.context);
            }
            (self.lib.thread_loop_destroy)(self.thread_loop);
        }
    }
}

impl Drop for VideoStream {
    fn drop(&mut self) {
        let lib = self.lib;
        // SAFETY: the thread is stopped (and joined) first, so no event
        // runs while the stream, connection and context are taken down.
        unsafe {
            (lib.thread_loop_stop)(self.thread_loop);
            if !self.stream.is_null() {
                (lib.stream_destroy)(self.stream);
            }
            if !self.core.is_null() {
                (lib.core_disconnect)(self.core);
            }
            if !self.context.is_null() {
                (lib.context_destroy)(self.context);
            }
            (lib.thread_loop_destroy)(self.thread_loop);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_ne_bytes()).collect()
    }

    /// The offer, word by word, as libspa's own pod builder writes it
    /// (checked once against the `pipewire` crate's serializer).
    #[test]
    fn offer_matches_spa() {
        #[rustfmt::skip]
        let spa: [u32; 58] = [
            0xe0, TYPE_OBJECT, OBJECT_FORMAT, PARAM_ENUM_FORMAT,
            // media type: Id video, padded
            1, 0, 4, TYPE_ID, 2, 0,
            // media subtype: Id raw, padded
            2, 0, 4, TYPE_ID, 1, 0,
            // video format: Enum of Ids, default BGRx; 36 bytes then padding
            0x20001, 0, 0x24, TYPE_CHOICE, CHOICE_ENUM, 0, 4, TYPE_ID, 8, 8, 7, 12, 11, 0,
            // size: Range of Rectangles
            0x20003, 0, 0x28, TYPE_CHOICE, CHOICE_RANGE, 0, 8, TYPE_RECTANGLE, 1920, 1080, 1, 1, 8192, 8192,
            // framerate: Range of Fractions
            0x20004, 0, 0x28, TYPE_CHOICE, CHOICE_RANGE, 0, 8, TYPE_FRACTION, 60, 1, 0, 1, 1000, 1,
        ];
        assert_eq!(video_offer(None), spa);
    }

    #[test]
    fn offer_for_a_fixed_size() {
        let o = video_offer(Some((1280, 720)));
        // Body size counts everything after the 8-byte header.
        assert_eq!(o[0] as usize, (o.len() - 2) * 4);
        let at = o.windows(2).position(|w| w == [FORMAT_VIDEO_SIZE, 0]).unwrap();
        assert_eq!(&o[at + 2..at + 6], &[8, TYPE_RECTANGLE, 1280, 720]);
        assert_eq!(o.len() % 2, 0);
    }

    #[test]
    fn reads_a_format() {
        // As the `pipewire` crate wrote it: video, RGBA, 1280x800.
        #[rustfmt::skip]
        let pod = bytes(&[
            0x50, TYPE_OBJECT, OBJECT_FORMAT, PARAM_FORMAT,
            1, 0, 4, TYPE_ID, 2, 0,
            0x20001, 0, 4, TYPE_ID, 11, 0,
            0x20003, 0, 8, TYPE_RECTANGLE, 1280, 800,
        ]);
        assert_eq!(video_format(&pod), Some(VideoFormat { format: RGBA, width: 1280, height: 800, modifier: None }));
    }

    #[test]
    fn reads_choices_and_its_own_offer() {
        // The offer itself reads as its preferred values.
        let offer = bytes(&video_offer(None));
        assert_eq!(video_format(&offer), Some(VideoFormat { format: BGRX, width: 1920, height: 1080, modifier: None }));
        // The graphics-memory offer reads with its layout.
        let gpu = bytes(&gpu_offer(BGRA, Some((1280, 720))));
        assert_eq!(
            video_format(&gpu),
            Some(VideoFormat { format: BGRA, width: 1280, height: 720, modifier: Some(MODIFIER_LINEAR) })
        );
        let fixed = bytes(&video_offer(Some((1920, 1080))));
        assert_eq!(video_format(&fixed).map(|f| (f.width, f.height)), Some((1920, 1080)));
    }

    #[test]
    fn refuses_broken_pods() {
        let offer = bytes(&video_offer(None));
        assert_eq!(video_format(&offer[..40]), None);
        assert_eq!(video_format(&[]), None);
        let mut other = offer.clone();
        other[4] = TYPE_CHOICE as u8;
        assert_eq!(video_format(&other), None);
        // A property running past the end.
        let mut long = offer.clone();
        long[24] = 0xff;
        assert_eq!(video_format(&long), None);
    }

    /// Sizes and offsets as a C compiler lays out PipeWire 1.6's headers
    /// on a 64-bit machine.
    #[test]
    #[cfg(target_pointer_width = "64")]
    fn layouts_match_the_headers() {
        use std::mem::{offset_of, size_of};
        assert_eq!(size_of::<Hook>(), 48);
        assert_eq!(size_of::<StreamEvents>(), 96);
        assert_eq!(offset_of!(StreamEvents, param_changed), 40);
        assert_eq!(offset_of!(StreamEvents, process), 64);
        assert_eq!(size_of::<SpaBuffer>(), 24);
        assert_eq!(offset_of!(SpaBuffer, datas), 16);
        assert_eq!(size_of::<SpaData>(), 40);
        assert_eq!(offset_of!(SpaData, maxsize), 20);
        assert_eq!(offset_of!(SpaData, data), 24);
        assert_eq!(offset_of!(SpaData, chunk), 32);
        assert_eq!(size_of::<SpaChunk>(), 16);
        assert_eq!(offset_of!(SpaChunk, stride), 8);
    }
}
