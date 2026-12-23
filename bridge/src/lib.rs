//! A stand-in for `libpulse.so.0`.
//!
//! Soloist loads PulseAudio at run time. The Kindle has none, so this library implements the
//! functions Soloist looks up and forwards the sound to Spindle over a Unix socket.

#![allow(clippy::missing_safety_doc)]

mod abi;
mod link;
mod pcm;
mod sync;

use abi::*;
use link::Link;
use std::collections::VecDeque;
use std::ffi::{c_char, c_int, c_void};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use sync::LoopLock;

/// Sound handed to Spindle but not yet taken by the audio system. Small, so pausing is quick.
const IN_FLIGHT_FRAMES: usize = 4096;
const CHUNK_FRAMES: usize = 1024;
const DEFAULT_BUFFER: Duration = Duration::from_millis(500);
const DRIVER: &[u8] = b"spindle\0";

type Callback<F> = Mutex<Option<(F, usize)>>;
type ContextNotify = extern "C" fn(*const Context, *mut c_void);
type ContextSuccess = extern "C" fn(*const Context, c_int, *mut c_void);
type ContextEvent = extern "C" fn(*const Context, c_int, u32, *mut c_void);
type SinkInputCallback = extern "C" fn(*const Context, *const SinkInputInfo, c_int, *mut c_void);
type StreamNotify = extern "C" fn(*const Stream, *mut c_void);
type StreamSuccess = extern "C" fn(*const Stream, c_int, *mut c_void);
type Event = Box<dyn FnOnce() + Send>;

pub struct MainLoop {
    lock: LoopLock,
    events: Mutex<VecDeque<Event>>,
    wake: Condvar,
    stopping: AtomicBool,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl MainLoop {
    fn post(&self, event: impl FnOnce() + Send + 'static) {
        self.events.lock().unwrap().push_back(Box::new(event));
        self.wake.notify_one();
    }

    fn run(&self) {
        loop {
            let event = {
                let mut events = self.events.lock().unwrap();
                loop {
                    if self.stopping.load(SeqCst) {
                        return;
                    }
                    if let Some(event) = events.pop_front() {
                        break event;
                    }
                    events = self.wake.wait(events).unwrap();
                }
            };
            self.lock.lock();
            event();
            self.lock.unlock();
        }
    }
}

pub struct Operation(AtomicI32);

impl Operation {
    /// Runs `work` on the main loop and marks the returned operation done afterwards.
    fn start(main: &MainLoop, work: impl FnOnce() + Send + 'static) -> *const Operation {
        let operation = Arc::new(Operation(AtomicI32::new(OPERATION_RUNNING)));
        let handle = operation.clone();
        main.post(move || {
            work();
            operation.0.store(OPERATION_DONE, SeqCst);
        });
        Arc::into_raw(handle)
    }
}

pub struct Context {
    main: Arc<MainLoop>,
    state: AtomicI32,
    error: AtomicI32,
    on_state: Callback<ContextNotify>,
    on_event: Callback<ContextEvent>,
    streams: Mutex<Vec<Weak<Stream>>>,
    next_index: AtomicU32,
}

impl Context {
    fn set_state(self: &Arc<Self>, state: c_int) {
        self.state.store(state, SeqCst);
        let callback = *self.on_state.lock().unwrap();
        if let Some((notify, data)) = callback {
            notify(Arc::as_ptr(self), data as *mut c_void);
        }
    }

    fn stream(&self, index: u32) -> Option<Arc<Stream>> {
        self.streams.lock().unwrap().iter().filter_map(Weak::upgrade).find(|s| s.index == index)
    }
}

struct Sound {
    waiting: VecDeque<u8>,
    target: usize,
    written: i64,
    played: i64,
    in_flight: usize,
    corked: bool,
    playing: bool,
    volume: u32,
    sink_latency: u64,
    closed: bool,
}

pub struct Stream {
    context: Arc<Context>,
    index: u32,
    spec: SampleSpec,
    frame: usize,
    state: AtomicI32,
    sound: Mutex<Sound>,
    changed: Condvar,
    link: Mutex<Option<Arc<Link>>>,
    timing: Mutex<Box<TimingInfo>>,
    on_state: Callback<StreamNotify>,
    on_started: Callback<StreamNotify>,
    on_underflow: Callback<StreamNotify>,
}

impl Stream {
    fn sound(&self) -> MutexGuard<'_, Sound> {
        self.sound.lock().unwrap()
    }

    fn set_state(self: &Arc<Self>, state: c_int) {
        self.state.store(state, SeqCst);
        self.notify(&self.on_state);
    }

    fn notify(self: &Arc<Self>, callback: &Callback<StreamNotify>) {
        let callback = *callback.lock().unwrap();
        if let Some((notify, data)) = callback {
            notify(Arc::as_ptr(self), data as *mut c_void);
        }
    }

    fn post(self: &Arc<Self>, event: impl FnOnce(&Arc<Stream>) + Send + 'static) {
        let stream = self.clone();
        self.context.main.post(move || event(&stream));
    }

    fn control(&self, kind: u32) {
        if let Some(link) = &*self.link.lock().unwrap() {
            let _ = link.send(kind, &[]);
        }
    }

    fn close(&self) {
        self.sound().closed = true;
        self.changed.notify_all();
        if let Some(link) = self.link.lock().unwrap().take() {
            link.close();
        }
    }

    fn open(self: &Arc<Self>) -> std::io::Result<()> {
        let link = Arc::new(Link::connect()?);
        let mut format = self.spec.rate.to_le_bytes().to_vec();
        format.extend_from_slice(&u32::from(self.spec.channels).to_le_bytes());
        link.send(link::FORMAT, &format)?;
        *self.link.lock().unwrap() = Some(link.clone());

        let (sender, receiver) = (self.clone(), self.clone());
        let replies = link.clone();
        thread::Builder::new().name("spindle-send".into()).spawn(move || sender.send(&link))?;
        thread::Builder::new()
            .name("spindle-acks".into())
            .spawn(move || receiver.receive(&replies))?;
        Ok(())
    }

    fn send(self: Arc<Self>, link: &Link) {
        let output_frame = 2 * usize::from(self.spec.channels);
        let mut input = Vec::new();
        let mut output = Vec::new();
        let mut gain = pcm::gain(self.sound().volume);
        loop {
            let target;
            {
                let mut sound = self.sound();
                loop {
                    if sound.closed {
                        return;
                    }
                    let room = sound.in_flight < IN_FLIGHT_FRAMES * output_frame;
                    if !sound.corked && room && sound.waiting.len() >= self.frame {
                        break;
                    }
                    sound = self.changed.wait(sound).unwrap();
                }
                let frames = (sound.waiting.len() / self.frame).min(CHUNK_FRAMES);
                input.clear();
                input.extend(sound.waiting.drain(..frames * self.frame));
                sound.in_flight += frames * output_frame;
                target = pcm::gain(sound.volume);
                if !sound.playing {
                    sound.playing = true;
                    self.post(|stream| stream.notify(&stream.on_started));
                }
            }
            output.clear();
            pcm::convert(self.spec.format, &input, gain, target, &mut output);
            gain = target;
            if link.send(link::PCM, &output).is_err() {
                self.fail();
                return;
            }
        }
    }

    fn receive(self: Arc<Self>, link: &Link) {
        let output_frame = 2 * usize::from(self.spec.channels);
        while let Ok((kind, value)) = link.receive() {
            let mut sound = self.sound();
            match kind {
                link::PLAYED => {
                    let bytes = (value as usize).min(sound.in_flight);
                    sound.in_flight -= bytes;
                    sound.played += (bytes / output_frame * self.frame) as i64;
                    let empty = sound.in_flight == 0 && sound.waiting.len() < self.frame;
                    if empty && sound.playing && !sound.corked {
                        sound.playing = false;
                        self.post(|stream| stream.notify(&stream.on_underflow));
                    }
                }
                link::LATENCY => sound.sink_latency = u64::from(value),
                _ => {}
            }
            drop(sound);
            self.changed.notify_all();
        }
        self.fail();
    }

    fn fail(self: &Arc<Self>) {
        let mut sound = self.sound();
        if std::mem::replace(&mut sound.closed, true) {
            return;
        }
        drop(sound);
        self.changed.notify_all();
        self.post(|stream| stream.set_state(STREAM_FAILED));
    }
}

unsafe fn shared<T>(pointer: *const T) -> Arc<T> {
    unsafe {
        Arc::increment_strong_count(pointer);
        Arc::from_raw(pointer)
    }
}

fn microseconds(bytes: usize, frame: usize, rate: u32) -> u64 {
    if frame == 0 || rate == 0 {
        return 0;
    }
    (bytes / frame) as u64 * 1_000_000 / u64::from(rate)
}

fn now() -> Timeval {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    Timeval { sec: now.as_secs() as i64, usec: i64::from(now.subsec_micros()) }
}

fn cvolume(channels: u8, value: u32) -> Cvolume {
    let mut values = [0; CHANNELS_MAX];
    values[..usize::from(channels).min(CHANNELS_MAX)].fill(value);
    Cvolume { channels, values }
}

#[unsafe(no_mangle)]
pub extern "C" fn pa_threaded_mainloop_new() -> *const MainLoop {
    Arc::into_raw(Arc::new(MainLoop {
        lock: LoopLock::new(),
        events: Mutex::default(),
        wake: Condvar::new(),
        stopping: AtomicBool::new(false),
        thread: Mutex::default(),
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_threaded_mainloop_free(main: *const MainLoop) {
    unsafe {
        pa_threaded_mainloop_stop(main);
        drop(Arc::from_raw(main));
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_threaded_mainloop_start(main: *const MainLoop) -> c_int {
    let main = unsafe { shared(main) };
    let runner = main.clone();
    match thread::Builder::new().name("spindle-loop".into()).spawn(move || runner.run()) {
        Ok(handle) => {
            *main.thread.lock().unwrap() = Some(handle);
            0
        }
        Err(_) => -1,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_threaded_mainloop_stop(main: *const MainLoop) {
    let main = unsafe { shared(main) };
    {
        let _events = main.events.lock().unwrap();
        main.stopping.store(true, SeqCst);
    }
    main.wake.notify_all();
    let handle = main.thread.lock().unwrap().take();
    if let Some(handle) = handle {
        let _ = handle.join();
    }
    let unsent = std::mem::take(&mut *main.events.lock().unwrap());
    drop(unsent);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_threaded_mainloop_lock(main: *const MainLoop) {
    unsafe { &*main }.lock.lock();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_threaded_mainloop_unlock(main: *const MainLoop) {
    unsafe { &*main }.lock.unlock();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_threaded_mainloop_wait(main: *const MainLoop) {
    unsafe { &*main }.lock.wait();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_threaded_mainloop_signal(main: *const MainLoop, _accept: c_int) {
    unsafe { &*main }.lock.signal();
}

/// The result is only ever passed back to `pa_context_new`.
#[unsafe(no_mangle)]
pub extern "C" fn pa_threaded_mainloop_get_api(main: *const MainLoop) -> *const MainLoop {
    main
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_context_new(
    main: *const MainLoop,
    _name: *const c_char,
) -> *const Context {
    Arc::into_raw(Arc::new(Context {
        main: unsafe { shared(main) },
        state: AtomicI32::new(0),
        error: AtomicI32::new(0),
        on_state: Mutex::default(),
        on_event: Mutex::default(),
        streams: Mutex::default(),
        next_index: AtomicU32::new(0),
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_context_unref(context: *const Context) {
    drop(unsafe { Arc::from_raw(context) });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_context_connect(
    context: *const Context,
    _server: *const c_char,
    _flags: c_int,
    _spawn: *const c_void,
) -> c_int {
    let context = unsafe { shared(context) };
    if std::env::var_os(link::SOCKET_VAR).is_none() {
        context.error.store(ERR_CONNECTION_REFUSED, SeqCst);
        context.state.store(CONTEXT_FAILED, SeqCst);
        return -ERR_CONNECTION_REFUSED;
    }
    context.state.store(1, SeqCst);
    let ready = context.clone();
    context.main.post(move || {
        if ready.state.load(SeqCst) == 1 {
            ready.set_state(CONTEXT_READY);
        }
    });
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_context_disconnect(context: *const Context) {
    let context = unsafe { shared(context) };
    let streams = std::mem::take(&mut *context.streams.lock().unwrap());
    for stream in streams.iter().filter_map(Weak::upgrade) {
        stream.close();
        stream.state.store(STREAM_TERMINATED, SeqCst);
    }
    context.set_state(CONTEXT_TERMINATED);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_context_errno(context: *const Context) -> c_int {
    unsafe { context.as_ref() }.map_or(ERR_INVALID, |context| context.error.load(SeqCst))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_context_get_state(context: *const Context) -> c_int {
    unsafe { &*context }.state.load(SeqCst)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_context_set_state_callback(
    context: *const Context,
    callback: Option<ContextNotify>,
    data: *mut c_void,
) {
    *unsafe { &*context }.on_state.lock().unwrap() = callback.map(|c| (c, data as usize));
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_context_set_subscribe_callback(
    context: *const Context,
    callback: Option<ContextEvent>,
    data: *mut c_void,
) {
    *unsafe { &*context }.on_event.lock().unwrap() = callback.map(|c| (c, data as usize));
}

fn context_success(
    context: Arc<Context>,
    success: bool,
    callback: Option<ContextSuccess>,
    data: usize,
) -> *const Operation {
    let main = context.main.clone();
    Operation::start(&main, move || {
        if let Some(callback) = callback {
            callback(Arc::as_ptr(&context), c_int::from(success), data as *mut c_void);
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_context_subscribe(
    context: *const Context,
    _mask: c_int,
    callback: Option<ContextSuccess>,
    data: *mut c_void,
) -> *const Operation {
    context_success(unsafe { shared(context) }, true, callback, data as usize)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_context_set_sink_input_volume(
    context: *const Context,
    index: u32,
    volume: *const Cvolume,
    callback: Option<ContextSuccess>,
    data: *mut c_void,
) -> *const Operation {
    let context = unsafe { shared(context) };
    let volume = unsafe { pa_cvolume_avg(volume) };
    let stream = context.stream(index);
    if let Some(stream) = &stream {
        stream.sound().volume = volume;
        let context = context.clone();
        context.main.clone().post(move || {
            let callback = *context.on_event.lock().unwrap();
            if let Some((notify, data)) = callback {
                let data = data as *mut c_void;
                notify(Arc::as_ptr(&context), EVENT_SINK_INPUT_CHANGE, index, data);
            }
        });
    }
    context_success(context, stream.is_some(), callback, data as usize)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_context_get_sink_input_info(
    context: *const Context,
    index: u32,
    callback: Option<SinkInputCallback>,
    data: *mut c_void,
) -> *const Operation {
    let context = unsafe { shared(context) };
    let data = data as usize;
    let main = context.main.clone();
    Operation::start(&main, move || {
        let Some(callback) = callback else { return };
        let target = Arc::as_ptr(&context);
        let data = data as *mut c_void;
        let Some(stream) = context.stream(index) else {
            callback(target, ptr::null(), -1, data);
            return;
        };
        let channels = stream.spec.channels;
        let info = {
            let sound = stream.sound();
            let mut map = [0; CHANNELS_MAX];
            if channels == 2 {
                map[..2].copy_from_slice(&[1, 2]);
            }
            SinkInputInfo {
                index,
                name: DRIVER.as_ptr().cast(),
                owner_module: INVALID,
                client: 0,
                sink: 0,
                sample_spec: stream.spec,
                channel_map: ChannelMap { channels, map },
                volume: cvolume(channels, sound.volume),
                buffer_usec: microseconds(sound.waiting.len(), stream.frame, stream.spec.rate),
                sink_usec: sound.sink_latency,
                resample_method: ptr::null(),
                driver: DRIVER.as_ptr().cast(),
                mute: 0,
                proplist: ptr::null_mut(),
                corked: c_int::from(sound.corked),
                has_volume: 1,
                volume_writable: 1,
                format: ptr::null_mut(),
            }
        };
        callback(target, &info, 0, data);
        callback(target, ptr::null(), 1, data);
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_stream_new(
    context: *const Context,
    _name: *const c_char,
    spec: *const SampleSpec,
    _map: *const ChannelMap,
) -> *const Stream {
    let context = unsafe { shared(context) };
    let spec = unsafe { *spec };
    let size = pcm::sample_size(spec.format);
    let (Some(size), 1..=2, 1..=192_000) = (size, spec.channels, spec.rate) else {
        context.error.store(ERR_INVALID, SeqCst);
        return ptr::null();
    };
    let stream = Arc::new(Stream {
        index: context.next_index.fetch_add(1, SeqCst),
        context: context.clone(),
        spec,
        frame: size * usize::from(spec.channels),
        state: AtomicI32::new(0),
        sound: Mutex::new(Sound {
            waiting: VecDeque::new(),
            target: 0,
            written: 0,
            played: 0,
            in_flight: 0,
            corked: false,
            playing: false,
            volume: VOLUME_NORM,
            sink_latency: 0,
            closed: false,
        }),
        changed: Condvar::new(),
        link: Mutex::default(),
        timing: Mutex::default(),
        on_state: Mutex::default(),
        on_started: Mutex::default(),
        on_underflow: Mutex::default(),
    });
    let mut streams = context.streams.lock().unwrap();
    streams.retain(|stream| stream.strong_count() > 0);
    streams.push(Arc::downgrade(&stream));
    Arc::into_raw(stream)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_stream_new_with_proplist(
    context: *const Context,
    name: *const c_char,
    spec: *const SampleSpec,
    map: *const ChannelMap,
    _properties: *mut c_void,
) -> *const Stream {
    unsafe { pa_stream_new(context, name, spec, map) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_stream_unref(stream: *const Stream) {
    drop(unsafe { Arc::from_raw(stream) });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_stream_connect_playback(
    stream: *const Stream,
    _device: *const c_char,
    attributes: *const BufferAttr,
    flags: c_int,
    volume: *const Cvolume,
    _sync: *const Stream,
) -> c_int {
    let stream = unsafe { shared(stream) };
    if stream.state.load(SeqCst) != 0 {
        return -ERR_BAD_STATE;
    }
    {
        let mut sound = stream.sound();
        let requested = unsafe { attributes.as_ref() }.map_or(INVALID, |a| a.tlength);
        let default = stream.spec.rate as usize * DEFAULT_BUFFER.as_millis() as usize / 1000;
        sound.target = match requested {
            INVALID | 0 => default * stream.frame,
            bytes => (bytes as usize).max(CHUNK_FRAMES * stream.frame),
        };
        sound.corked = flags & STREAM_START_CORKED != 0;
        if let Some(volume) = unsafe { volume.as_ref() } {
            sound.volume = unsafe { pa_cvolume_avg(volume) };
        }
    }
    stream.state.store(STREAM_CREATING, SeqCst);
    stream.post(|stream| {
        if stream.state.load(SeqCst) != STREAM_CREATING {
            return;
        }
        match stream.open() {
            Ok(()) => stream.set_state(STREAM_READY),
            Err(_) => {
                stream.context.error.store(ERR_CONNECTION_REFUSED, SeqCst);
                stream.set_state(STREAM_FAILED);
            }
        }
    });
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_stream_disconnect(stream: *const Stream) -> c_int {
    let stream = unsafe { shared(stream) };
    stream.close();
    stream.state.store(STREAM_TERMINATED, SeqCst);
    stream.post(|stream| stream.notify(&stream.on_state));
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_stream_get_state(stream: *const Stream) -> c_int {
    unsafe { &*stream }.state.load(SeqCst)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_stream_get_index(stream: *const Stream) -> u32 {
    unsafe { &*stream }.index
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_stream_is_corked(stream: *const Stream) -> c_int {
    c_int::from(unsafe { &*stream }.sound().corked)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_stream_writable_size(stream: *const Stream) -> usize {
    let stream = unsafe { &*stream };
    if stream.state.load(SeqCst) != STREAM_READY {
        return usize::MAX;
    }
    let sound = stream.sound();
    let room = sound.target.saturating_sub((sound.written - sound.played).max(0) as usize);
    room - room % stream.frame
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_stream_write(
    stream: *const Stream,
    data: *const c_void,
    length: usize,
    free: Option<extern "C" fn(*mut c_void)>,
    offset: i64,
    seek: c_int,
) -> c_int {
    let stream = unsafe { &*stream };
    let usable = stream.state.load(SeqCst) == STREAM_READY
        && length.is_multiple_of(stream.frame)
        && offset == 0
        && seek == 0;
    if usable && length > 0 {
        let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), length) };
        let mut sound = stream.sound();
        sound.waiting.extend(bytes);
        sound.written += length as i64;
        drop(sound);
        stream.changed.notify_all();
    }
    if let Some(free) = free {
        free(data.cast_mut());
    }
    if usable { 0 } else { -ERR_INVALID }
}

fn stream_success(
    stream: Arc<Stream>,
    callback: Option<StreamSuccess>,
    data: *mut c_void,
) -> *const Operation {
    let main = stream.context.main.clone();
    let data = data as usize;
    Operation::start(&main, move || {
        if let Some(callback) = callback {
            callback(Arc::as_ptr(&stream), 1, data as *mut c_void);
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_stream_cork(
    stream: *const Stream,
    corked: c_int,
    callback: Option<StreamSuccess>,
    data: *mut c_void,
) -> *const Operation {
    let stream = unsafe { shared(stream) };
    stream.sound().corked = corked != 0;
    stream.control(if corked != 0 { link::CORK } else { link::UNCORK });
    stream.changed.notify_all();
    stream_success(stream, callback, data)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_stream_flush(
    stream: *const Stream,
    callback: Option<StreamSuccess>,
    data: *mut c_void,
) -> *const Operation {
    let stream = unsafe { shared(stream) };
    {
        let mut sound = stream.sound();
        sound.written -= sound.waiting.len() as i64;
        sound.waiting.clear();
        sound.playing = false;
    }
    stream.control(link::FLUSH);
    stream_success(stream, callback, data)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_stream_update_timing_info(
    stream: *const Stream,
    callback: Option<StreamSuccess>,
    data: *mut c_void,
) -> *const Operation {
    stream_success(unsafe { shared(stream) }, callback, data)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_stream_get_timing_info(stream: *const Stream) -> *const TimingInfo {
    let stream = unsafe { &*stream };
    let sound = stream.sound();
    let mut timing = stream.timing.lock().unwrap();
    **timing = TimingInfo {
        timestamp: now(),
        synchronized_clocks: 1,
        sink_usec: sound.sink_latency,
        playing: c_int::from(sound.playing && !sound.corked),
        write_index: sound.written,
        read_index: sound.played,
        configured_sink_usec: sound.sink_latency,
        since_underrun: sound.played,
        ..TimingInfo::default()
    };
    &**timing
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_stream_set_state_callback(
    stream: *const Stream,
    callback: Option<StreamNotify>,
    data: *mut c_void,
) {
    *unsafe { &*stream }.on_state.lock().unwrap() = callback.map(|c| (c, data as usize));
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_stream_set_started_callback(
    stream: *const Stream,
    callback: Option<StreamNotify>,
    data: *mut c_void,
) {
    *unsafe { &*stream }.on_started.lock().unwrap() = callback.map(|c| (c, data as usize));
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_stream_set_underflow_callback(
    stream: *const Stream,
    callback: Option<StreamNotify>,
    data: *mut c_void,
) {
    *unsafe { &*stream }.on_underflow.lock().unwrap() = callback.map(|c| (c, data as usize));
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_operation_get_state(operation: *const Operation) -> c_int {
    unsafe { &*operation }.0.load(SeqCst)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_operation_unref(operation: *const Operation) {
    drop(unsafe { Arc::from_raw(operation) });
}

/// Properties only describe the program to a sound server, so they are accepted and ignored.
#[unsafe(no_mangle)]
pub extern "C" fn pa_proplist_new() -> *mut u8 {
    Box::into_raw(Box::new(0))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_proplist_free(properties: *mut u8) {
    if !properties.is_null() {
        drop(unsafe { Box::from_raw(properties) });
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pa_proplist_sets(_: *mut u8, _: *const c_char, _: *const c_char) -> c_int {
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_cvolume_set(
    volume: *mut Cvolume,
    channels: u32,
    value: u32,
) -> *mut Cvolume {
    unsafe { volume.write(cvolume(channels.min(CHANNELS_MAX as u32) as u8, value)) };
    volume
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_cvolume_avg(volume: *const Cvolume) -> u32 {
    let volume = unsafe { &*volume };
    let channels = usize::from(volume.channels).min(CHANNELS_MAX);
    let total: u64 = volume.values[..channels].iter().map(|&v| u64::from(v)).sum();
    total.checked_div(channels as u64).unwrap_or(0) as u32
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_gettimeofday(time: *mut Timeval) -> *mut Timeval {
    unsafe { time.write(now()) };
    time
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_timeval_diff(a: *const Timeval, b: *const Timeval) -> u64 {
    let total = |t: Timeval| t.sec * 1_000_000 + t.usec;
    unsafe { total(*a).abs_diff(total(*b)) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_usec_to_bytes(time: u64, spec: *const SampleSpec) -> usize {
    let spec = unsafe { &*spec };
    let frame = pcm::sample_size(spec.format).unwrap_or(0) * usize::from(spec.channels);
    (time * u64::from(spec.rate) / 1_000_000) as usize * frame
}

#[unsafe(no_mangle)]
pub extern "C" fn pa_strerror(error: c_int) -> *const c_char {
    let text: &[u8] = match error.abs() {
        0 => b"OK\0",
        ERR_CONNECTION_REFUSED => b"Spindle is not listening for sound\0",
        ERR_BAD_STATE => b"Bad state\0",
        _ => b"Invalid argument\0",
    };
    text.as_ptr().cast()
}
