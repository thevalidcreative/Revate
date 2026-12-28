//! Recording a Wayland desktop.
//!
//! The desktop sends pictures through PipeWire, but only when something
//! changed, so a second thread hands the newest one to FFmpeg at a steady rate.
//! The pointer comes beside the pictures and goes into the trail, which keeps
//! it out of the video and lets the editor draw its own.

use std::cell::RefCell;
use std::fs::File;
use std::io::Write;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use pipewire as pw;
use pw::spa;
use spa::param::video::VideoFormat;

use super::portal::{Kind, Pointer, Share};
use crate::input::tracker;

/// How long the first picture may take.
const PATIENCE: Duration = Duration::from_secs(8);

/// The newest picture, always the size of the first one.
struct Picture {
    pixels: Arc<Vec<u8>>,
    width: usize,
    height: usize,
    /// FFmpeg's name for the pixels.
    format: &'static str,
}

#[derive(Default)]
struct Shared {
    picture: Mutex<Option<Picture>>,
    arrived: Condvar,
    /// Where the pointer is, in pixels of the picture.
    pointer: Mutex<Option<(f64, f64)>>,
    ended: AtomicBool,
    failure: Mutex<Option<String>>,
}

impl Shared {
    fn end(&self, reason: Option<String>) {
        if let Some(reason) = reason {
            self.failure.lock().unwrap().get_or_insert(reason);
        }
        self.ended.store(true, Ordering::SeqCst);
        self.arrived.notify_all();
    }
}

/// A screen or window being shared with us.
pub struct Cast {
    shared: Arc<Shared>,
    quit: pw::channel::Sender<()>,
    thread: Option<std::thread::JoinHandle<()>>,
    share: Option<Share>,
    pub kind: Kind,
    pub pointer: Pointer,
    pub width: u32,
    pub height: u32,
}

impl std::fmt::Debug for Cast {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Cast({:?}, {}x{})", self.kind, self.width, self.height)
    }
}

impl Cast {
    /// Ask the user what to share and start receiving it.
    pub fn ask(kind: Kind) -> Result<Self> {
        let share = Share::ask(kind)?;
        let remote = share.remote()?;
        let mut cast = Self::open(Some(remote), share.node, kind, share.pointer)?;
        let shared = cast.shared.clone();
        share.on_end(move || shared.end(None))?;
        cast.share = Some(share);
        Ok(cast)
    }

    /// Receive a PipeWire node.
    pub fn open(remote: Option<OwnedFd>, node: u32, kind: Kind, pointer: Pointer) -> Result<Self> {
        let shared = Arc::new(Shared::default());
        let (quit, stop) = pw::channel::channel();
        let thread = std::thread::Builder::new().name("revate-pipewire".into()).spawn({
            let shared = shared.clone();
            move || {
                let result = receive(remote, node, &shared, stop);
                shared.end(result.err().map(|e| format!("{e:#}")));
            }
        })?;
        let mut cast =
            Self { shared, quit, thread: Some(thread), share: None, kind, pointer, width: 0, height: 0 };
        let (picture, _) = cast
            .shared
            .arrived
            .wait_timeout_while(cast.shared.picture.lock().unwrap(), PATIENCE, |picture| {
                picture.is_none() && !cast.shared.ended.load(Ordering::SeqCst)
            })
            .unwrap();
        let Some((width, height)) = picture.as_ref().map(|p| (p.width, p.height)) else {
            drop(picture);
            let reason = cast.shared.failure.lock().unwrap().take();
            bail!("{}", reason.unwrap_or_else(|| "the desktop sent no picture".into()));
        };
        drop(picture);
        (cast.width, cast.height) = (width as u32, height as u32);
        Ok(cast)
    }

    /// True once the desktop has stopped sharing.
    pub fn has_ended(&self) -> bool {
        self.shared.ended.load(Ordering::SeqCst)
    }

    pub fn pointer_position(&self) -> Option<(f64, f64)> {
        *self.shared.pointer.lock().unwrap()
    }

    /// FFmpeg's name for the pixels [`Cast::feed`] sends.
    pub fn format(&self) -> &'static str {
        self.shared.picture.lock().unwrap().as_ref().map_or("bgr0", |p| p.format)
    }

    /// Send pictures at a steady rate until the reader goes away or sharing ends.
    pub fn feed(&self, fps: u32) -> Result<OwnedFd> {
        if self.has_ended() {
            bail!("the desktop is no longer sharing its screen");
        }
        let mut ends = [0; 2];
        if unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
            return Err(std::io::Error::last_os_error()).context("no pipe could be opened");
        }
        let (read, mut write) =
            unsafe { (OwnedFd::from_raw_fd(ends[0]), File::from_raw_fd(ends[1])) };
        // Fewer, larger writes. The limit may be lower, which is fine.
        unsafe { libc::fcntl(write.as_raw_fd(), libc::F_SETPIPE_SZ, 1 << 20) };
        let shared = self.shared.clone();
        std::thread::Builder::new().name("revate-frames".into()).spawn(move || {
            let step = Duration::from_secs_f64(1.0 / fps.max(1) as f64);
            let mut due = Instant::now();
            while !shared.ended.load(Ordering::SeqCst) {
                let picture = shared.picture.lock().unwrap().as_ref().map(|p| p.pixels.clone());
                let Some(pixels) = picture else { break };
                if write.write_all(&pixels).is_err() {
                    break;
                }
                drop(pixels);
                due += step;
                match due.checked_duration_since(Instant::now()) {
                    Some(wait) => std::thread::sleep(wait),
                    // Too slow: skip pictures instead of falling behind.
                    None => due = Instant::now(),
                }
            }
        })?;
        Ok(read)
    }
}

impl Drop for Cast {
    fn drop(&mut self) {
        self.shared.end(None);
        let _ = self.quit.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Everything the PipeWire thread needs between two pictures.
struct Receiver {
    shared: Arc<Shared>,
    format: Option<(VideoFormat, usize, usize)>,
    /// Memory of an older picture, ready to be written again.
    spare: Vec<u8>,
    shapes: super::cursors::Shapes,
}

fn receive(
    remote: Option<OwnedFd>,
    node: u32,
    shared: &Arc<Shared>,
    stop: pw::channel::Receiver<()>,
) -> Result<()> {
    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(pw::init);
    let mainloop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&mainloop, None)?;
    let core = match remote {
        Some(fd) => context.connect_fd_rc(fd, None),
        None => context.connect_rc(None),
    }
    .context("PipeWire is not running")?;
    let _stop = stop.attach(mainloop.loop_(), {
        let mainloop = mainloop.clone();
        move |()| mainloop.quit()
    });

    let properties = pw::properties::properties! {
        *pw::keys::MEDIA_TYPE => "Video",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::MEDIA_ROLE => "Screen",
    };
    let stream = pw::stream::StreamBox::new(&core, "Revate", properties)?;
    let failure: Rc<RefCell<Option<String>>> = Rc::default();
    let receiver = Receiver {
        shared: shared.clone(),
        format: None,
        spare: Vec::new(),
        shapes: Default::default(),
    };
    let _listener = stream
        .add_local_listener_with_user_data(receiver)
        .state_changed({
            let (mainloop, failure) = (mainloop.clone(), failure.clone());
            move |_, _, old, new| {
                use pw::stream::StreamState::*;
                match (old, new) {
                    (_, Error(reason)) => {
                        *failure.borrow_mut() = Some(reason);
                        mainloop.quit();
                    }
                    (Paused | Streaming, Unconnected) => mainloop.quit(),
                    _ => {}
                }
            }
        })
        .param_changed(|stream, receiver, id, param| {
            let Some(param) = param.filter(|_| id == spa::param::ParamType::Format.as_raw()) else { return };
            let mut info = spa::param::video::VideoInfoRaw::new();
            if info.parse(param).is_err() {
                return;
            }
            let size = info.size();
            receiver.format = Some((info.format(), size.width as usize, size.height as usize));
            let params = wanted_buffers();
            let mut pods: Vec<&spa::pod::Pod> =
                params.iter().filter_map(|bytes| spa::pod::Pod::from_bytes(bytes)).collect();
            if let Err(error) = stream.update_params(&mut pods) {
                eprintln!("[wayland] buffers could not be agreed on: {error}");
            }
        })
        .process(|stream, receiver| {
            // Only the newest picture matters, but every pointer position does.
            loop {
                let buffer = unsafe { stream.dequeue_raw_buffer() };
                if buffer.is_null() {
                    break;
                }
                unsafe {
                    receiver.take(&*(*buffer).buffer);
                    stream.queue_raw_buffer(buffer);
                }
            }
        })
        .register()?;

    let bytes = wanted_format();
    let mut params = [spa::pod::Pod::from_bytes(&bytes).context("bad format")?];
    use pw::stream::StreamFlags;
    stream.connect(
        spa::utils::Direction::Input,
        Some(node),
        StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS | StreamFlags::DONT_RECONNECT,
        &mut params,
    )?;
    mainloop.run();
    let reason = failure.borrow_mut().take();
    match reason {
        Some(reason) => bail!("the desktop stopped sending its screen: {reason}"),
        None => Ok(()),
    }
}

/// The first metadata block of a kind and its size, if the buffer has it.
unsafe fn meta<T>(buffer: &spa::sys::spa_buffer, kind: u32) -> Option<(&T, usize)> {
    if buffer.n_metas == 0 {
        return None;
    }
    std::slice::from_raw_parts(buffer.metas, buffer.n_metas as usize)
        .iter()
        .find(|m| m.type_ == kind && m.size as usize >= size_of::<T>() && !m.data.is_null())
        .map(|m| (&*(m.data as *const T), m.size as usize))
}

impl Receiver {
    unsafe fn take(&mut self, buffer: &spa::sys::spa_buffer) {
        if let Some((cursor, room)) = meta::<spa::sys::spa_meta_cursor>(buffer, spa::sys::SPA_META_Cursor) {
            // Zero means the pointer is somewhere else or hidden.
            if cursor.id != 0 {
                let at = (cursor.position.x as f64, cursor.position.y as f64);
                *self.shared.pointer.lock().unwrap() = Some(at);
                tracker::pointer_at(at.0, at.1);
                if let Some(shape) = self.shapes.read(cursor, room) {
                    crate::input::shape::set(shape);
                }
            }
        }

        let Some((format, width, height)) = self.format else { return };
        if buffer.n_datas == 0 {
            return;
        }
        let data = &*buffer.datas;
        let chunk = &*data.chunk;
        // A pointer that moved over a still screen comes without a picture.
        let empty = chunk.size == 0 || chunk.flags as u32 & spa::sys::SPA_CHUNK_FLAG_CORRUPTED != 0;
        if empty || data.data.is_null() {
            return;
        }
        let stride = if chunk.stride > 0 { chunk.stride as usize } else { width * 4 };
        let offset = chunk.offset as usize;
        let length = (data.maxsize as usize).saturating_sub(offset);
        if stride < width * 4 || length < stride * (height - 1) + width * 4 {
            return;
        }
        let pixels = std::slice::from_raw_parts((data.data as *const u8).add(offset), length);

        // Windows arrive in a larger picture with their place in it.
        let crop = meta::<spa::sys::spa_meta_region>(buffer, spa::sys::SPA_META_VideoCrop)
            .map(|(m, _)| m.region)
            .filter(|r| r.size.width > 0 && r.size.height > 0)
            .map_or((0, 0, width, height), |r| {
                let x = (r.position.x.max(0) as usize).min(width - 1);
                let y = (r.position.y.max(0) as usize).min(height - 1);
                (x, y, (r.size.width as usize).min(width - x), (r.size.height as usize).min(height - y))
            });
        let name = match format {
            VideoFormat::RGBx | VideoFormat::RGBA => "rgb0",
            _ => "bgr0",
        };
        self.show(pixels, stride, crop, name);
    }

    /// Copy a picture, fitted into the size of the first one: a video cannot
    /// change size halfway, but a window can.
    fn show(
        &mut self,
        pixels: &[u8],
        stride: usize,
        (x, y, w, h): (usize, usize, usize, usize),
        format: &'static str,
    ) {
        let first = self.shared.picture.lock().unwrap().as_ref().map(|p| (p.width, p.height));
        // Videos need even sizes.
        let (width, height) = first.unwrap_or((w & !1, h & !1));
        if width < 16 || height < 16 {
            return;
        }
        let mut out = std::mem::take(&mut self.spare);
        out.resize(width * height * 4, 0);
        let columns = w.min(width) * 4;
        for (row, line) in out.chunks_exact_mut(width * 4).enumerate() {
            let filled = if row < h { columns } else { 0 };
            let from = (y + row) * stride + x * 4;
            if filled > 0 {
                line[..filled].copy_from_slice(&pixels[from..from + filled]);
            }
            line[filled..].fill(0);
        }
        let new = Picture { pixels: Arc::new(out), width, height, format };
        let old = self.shared.picture.lock().unwrap().replace(new);
        self.shared.arrived.notify_all();
        // Reused unless it is still being sent.
        self.spare = old.and_then(|p| Arc::try_unwrap(p.pixels).ok()).unwrap_or_default();
    }
}

fn bytes(object: spa::pod::Object) -> Vec<u8> {
    let value = spa::pod::Value::Object(object);
    let out = std::io::Cursor::new(Vec::new());
    spa::pod::serialize::PodSerializer::serialize(out, &value).map(|(c, _)| c.into_inner()).unwrap_or_default()
}

fn wanted_format() -> Vec<u8> {
    use spa::param::format::{FormatProperties, MediaSubtype, MediaType};
    use spa::pod::property;
    use spa::utils::{Fraction, Rectangle};
    bytes(spa::pod::object!(
        spa::utils::SpaTypes::ObjectParamFormat,
        spa::param::ParamType::EnumFormat,
        property!(FormatProperties::MediaType, Id, MediaType::Video),
        property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
        property!(
            FormatProperties::VideoFormat,
            Choice,
            Enum,
            Id,
            VideoFormat::BGRx,
            VideoFormat::BGRx,
            VideoFormat::BGRA,
            VideoFormat::RGBx,
            VideoFormat::RGBA
        ),
        property!(
            FormatProperties::VideoSize,
            Choice,
            Range,
            Rectangle,
            Rectangle { width: 1920, height: 1080 },
            Rectangle { width: 1, height: 1 },
            Rectangle { width: 16384, height: 16384 }
        ),
        property!(
            FormatProperties::VideoFramerate,
            Choice,
            Range,
            Fraction,
            Fraction { num: 60, denom: 1 },
            Fraction { num: 0, denom: 1 },
            Fraction { num: 240, denom: 1 }
        ),
    ))
}

/// Ordinary memory, with room for the pointer and the crop beside the picture.
fn wanted_buffers() -> Vec<Vec<u8>> {
    use spa::pod::{ChoiceValue, Object, Property, PropertyFlags, Value};
    use spa::sys;
    use spa::utils::{Choice, ChoiceEnum, ChoiceFlags, Id};
    let property = |key, value| Property { key, flags: PropertyFlags::empty(), value };
    let meta = |kind: u32, size: Value| {
        bytes(Object {
            type_: sys::SPA_TYPE_OBJECT_ParamMeta,
            id: sys::SPA_PARAM_Meta,
            properties: vec![
                property(sys::SPA_PARAM_META_type, Value::Id(Id(kind))),
                property(sys::SPA_PARAM_META_size, size),
            ],
        })
    };
    let cursor = |side: usize| {
        (size_of::<sys::spa_meta_cursor>() + size_of::<sys::spa_meta_bitmap>() + side * side * 4) as i32
    };
    let memory = (1 << sys::SPA_DATA_MemPtr) | (1 << sys::SPA_DATA_MemFd);
    let choose = |choice| Value::Choice(ChoiceValue::Int(Choice(ChoiceFlags::empty(), choice)));
    vec![
        bytes(Object {
            type_: sys::SPA_TYPE_OBJECT_ParamBuffers,
            id: sys::SPA_PARAM_Buffers,
            properties: vec![property(
                sys::SPA_PARAM_BUFFERS_dataType,
                choose(ChoiceEnum::Flags { default: memory, flags: vec![] }),
            )],
        }),
        meta(sys::SPA_META_VideoCrop, Value::Int(size_of::<sys::spa_meta_region>() as i32)),
        // GNOME always sends room for 384 pixels, and offers nothing smaller.
        meta(
            sys::SPA_META_Cursor,
            choose(ChoiceEnum::Range { default: cursor(64), min: cursor(1), max: cursor(1024) }),
        ),
    ]
}
