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
/// Every chunk wakes both programs once, about 21 times a second.
const CHUNK_FRAMES: usize = 2048;
const MIN_BUFFER_FRAMES: usize = 1024;
/// As much as PulseAudio keeps for a caller that writes more than it was asked for.
const MAX_WAITING: usize = 4 << 20;
const DEFAULT_BUFFER: Duration = Duration::from_millis(500);
const DRIVER: &[u8] = b"spindle\0";

type Callback<F> = Mutex<Option<(F, usize)>>;
type ContextNotify = extern "C" fn(*const Context, *mut c_void);
type ContextSuccess = extern "C" fn(*const Context, c_int, *mut c_void);
type ContextEvent = extern "C" fn(*const Context, c_int, u32, *mut c_void);
type SinkInputCallback = extern "C" fn(*const Context, *const SinkInputInfo, c_int, *mut c_void);
type StreamNotify = extern "C" fn(*const Stream, *mut c_void);
type StreamSuccess = extern "C" fn(*const Stream, c_int, *mut c_void);

struct Event {
    /// The context's address, and the stream if the event is about one.
    owner: (usize, Option<u32>),
    operation: Option<Arc<Operation>>,
    work: Box<dyn FnOnce() + Send>,
}

pub struct MainLoop {
    lock: LoopLock,
    events: Mutex<VecDeque<Event>>,
    wake: Condvar,
    stopping: AtomicBool,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl MainLoop {
    fn post(&self, event: Event) {
        self.events.lock().unwrap().push_back(event);
        // Whoever holds the lock runs the event while waiting, or wakes the loop when letting go.
        if !self.lock.is_mine() {
            self.wake.notify_one();
        }
    }

    fn unlock(&self) {
        if self.lock.unlock() && !self.events.lock().unwrap().is_empty() {
            self.wake.notify_one();
        }
    }

    /// Callbacks may run as soon as the caller waits, so it runs them itself. Handing them to the
    /// loop would wake both threads for every answer.
    fn wait(&self) {
        let Some(seen) = self.lock.signals() else { return };
        while self.lock.signals() == Some(seen) {
            if self.stopping.load(SeqCst) || !self.run_next() {
                return self.lock.wait(seen);
            }
            self.lock.let_others_in();
        }
    }

    /// Forgets everything that was still to happen to a context, or to one of its streams.
    fn cancel(&self, context: usize, stream: Option<u32>) {
        let mut events = self.events.lock().unwrap();
        let (cancelled, kept): (VecDeque<_>, _) =
            std::mem::take(&mut *events).into_iter().partition(|event| {
                event.owner.0 == context && (stream.is_none() || event.owner.1 == stream)
            });
        *events = kept;
        drop(events);
        for operation in cancelled.iter().filter_map(|event| event.operation.as_ref()) {
            operation.0.store(OPERATION_CANCELLED, SeqCst);
        }
    }

    fn run(&self) {
        while self.wait_for_event() {
            self.lock.lock();
            self.run_next();
            self.lock.unlock();
        }
    }

    /// Only called with the lock held, so whoever holds it can still cancel.
    fn run_next(&self) -> bool {
        let event = self.events.lock().unwrap().pop_front();
        let Some(event) = event else { return false };
        (event.work)();
        if let Some(operation) = event.operation {
            operation.0.store(OPERATION_DONE, SeqCst);
        }
        true
    }

    fn wait_for_event(&self) -> bool {
        let mut events = self.events.lock().unwrap();
        while events.is_empty() && !self.stopping.load(SeqCst) {
            events = self.wake.wait(events).unwrap();
        }
        !self.stopping.load(SeqCst)
    }
}

pub struct Operation(AtomicI32);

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
    fn is_ready(&self) -> bool {
        self.state.load(SeqCst) == CONTEXT_READY
    }

    fn refuse(&self, error: c_int) -> c_int {
        self.error.store(error, SeqCst);
        -error
    }

    fn post(
        self: &Arc<Self>,
        stream: Option<u32>,
        operation: Option<Arc<Operation>>,
        work: impl FnOnce() + Send + 'static,
    ) {
        let owner = (Arc::as_ptr(self) as usize, stream);
        self.main.post(Event { owner, operation, work: Box::new(work) });
    }

    /// Runs `work` on the main loop and marks the returned operation done afterwards.
    fn operation(
        self: &Arc<Self>,
        stream: Option<u32>,
        work: impl FnOnce() + Send + 'static,
    ) -> *const Operation {
        let operation = Arc::new(Operation(AtomicI32::new(OPERATION_RUNNING)));
        self.post(stream, Some(operation.clone()), work);
        Arc::into_raw(operation)
    }

    fn set_state(self: &Arc<Self>, state: c_int) {
        self.state.store(state, SeqCst);
        let callback = *self.on_state.lock().unwrap();
        if let Some((notify, data)) = callback {
            notify(Arc::as_ptr(self), data as *mut c_void);
        }
        if state == CONTEXT_FAILED || state == CONTEXT_TERMINATED {
            self.unlink();
        }
    }

    /// Ends the streams and everything pending. No callback runs after this.
    fn unlink(self: &Arc<Self>) {
        let streams = std::mem::take(&mut *self.streams.lock().unwrap());
        for stream in streams.iter().filter_map(Weak::upgrade) {
            stream.set_state(STREAM_TERMINATED);
        }
        self.main.cancel(Arc::as_ptr(self) as usize, None);
        *self.on_state.lock().unwrap() = None;
        *self.on_event.lock().unwrap() = None;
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
    /// Frames sent but not yet played.
    in_flight: usize,
    corked: bool,
    playing: bool,
    volume: u32,
    gain: f32,
    sink_latency: u64,
    /// Present from when the stream is ready until it ends.
    link: Option<Arc<Link>>,
    input: Vec<u8>,
    message: Vec<u8>,
}

pub struct Stream {
    context: Arc<Context>,
    index: u32,
    spec: SampleSpec,
    frame: usize,
    state: AtomicI32,
    sound: Mutex<Sound>,
    receiver: Mutex<Option<JoinHandle<()>>>,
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
        if state == STREAM_FAILED || state == STREAM_TERMINATED {
            self.unlink();
        }
    }

    /// No callback runs after this.
    fn unlink(&self) {
        self.close();
        for callback in [&self.on_state, &self.on_started, &self.on_underflow] {
            *callback.lock().unwrap() = None;
        }
        self.context.streams.lock().unwrap().retain(|stream| !ptr::eq(stream.as_ptr(), self));
    }

    fn notify(self: &Arc<Self>, callback: &Callback<StreamNotify>) {
        let callback = *callback.lock().unwrap();
        if let Some((notify, data)) = callback {
            notify(Arc::as_ptr(self), data as *mut c_void);
        }
    }

    fn post(self: &Arc<Self>, event: impl FnOnce(&Arc<Stream>) + Send + 'static) {
        let stream = self.clone();
        self.context.post(Some(self.index), None, move || event(&stream));
    }

    fn open(self: &Arc<Self>) -> std::io::Result<()> {
        let link = Arc::new(Link::connect()?);
        let mut format = link::header(link::FORMAT, 8).to_vec();
        format.extend_from_slice(&self.spec.rate.to_le_bytes());
        format.extend_from_slice(&u32::from(self.spec.channels).to_le_bytes());
        link.send(&format)?;

        let (stream, replies) = (self.clone(), link.clone());
        let mut sound = self.sound();
        let receiver = thread::Builder::new()
            .name("spindle-sound".into())
            .spawn(move || stream.receive(&replies))?;
        *self.receiver.lock().unwrap() = Some(receiver);
        sound.gain = pcm::gain(sound.volume);
        sound.link = Some(link);
        Ok(())
    }

    /// Stops the sound and forgets what was still to happen. Nothing is posted without a link.
    fn close(&self) {
        let link = self.sound().link.take();
        if let Some(link) = link {
            link.close();
        }
        let receiver = self.receiver.lock().unwrap().take();
        if let Some(receiver) = receiver {
            let _ = receiver.join();
        }
        self.context.main.cancel(Arc::as_ptr(&self.context) as usize, Some(self.index));
    }

    fn fail(self: &Arc<Self>, sound: &mut Sound) {
        if let Some(link) = sound.link.take() {
            link.close();
            self.post(|stream| stream.set_state(STREAM_FAILED));
        }
    }

    /// Sends as much as Spindle may hold. The sound stays locked until it is sent, so none can
    /// follow a pause or a flush.
    fn send(self: &Arc<Self>, sound: &mut Sound) {
        let Some(link) = sound.link.clone() else { return };
        while !sound.corked {
            let frames = (sound.waiting.len() / self.frame).min(CHUNK_FRAMES);
            if frames == 0 || sound.in_flight + frames > IN_FLIGHT_FRAMES {
                break;
            }
            sound.input.clear();
            sound.input.extend(sound.waiting.drain(..frames * self.frame));
            let size = frames * 2 * usize::from(self.spec.channels);
            sound.message.clear();
            sound.message.extend_from_slice(&link::header(link::PCM, size));
            let gain = pcm::gain(sound.volume);
            pcm::convert(self.spec.format, &sound.input, sound.gain, gain, &mut sound.message);
            sound.gain = gain;
            sound.in_flight += frames;
            if !sound.playing {
                sound.playing = true;
                self.post(|stream| stream.notify(&stream.on_started));
            }
            if link.send(&sound.message).is_err() {
                self.fail(sound);
                return;
            }
        }
        let empty = sound.in_flight == 0 && sound.waiting.is_empty();
        if empty && sound.playing && !sound.corked {
            sound.playing = false;
            self.post(|stream| stream.notify(&stream.on_underflow));
        }
    }

    fn control(self: &Arc<Self>, sound: &mut Sound, kind: u32) {
        let sent = sound.link.as_ref().map(|link| link.send(&link::header(kind, 0)));
        if let Some(Err(_)) = sent {
            self.fail(sound);
        }
    }

    fn receive(self: Arc<Self>, link: &Link) {
        while let Ok((kind, value)) = link.receive() {
            let mut sound = self.sound();
            match kind {
                link::PLAYED => {
                    let frames = value as usize / (2 * usize::from(self.spec.channels));
                    let frames = frames.min(sound.in_flight);
                    sound.in_flight -= frames;
                    sound.played += (frames * self.frame) as i64;
                    self.send(&mut sound);
                }
                link::LATENCY => sound.sink_latency = u64::from(value),
                _ => {}
            }
        }
        self.fail(&mut self.sound());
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
    // A caller that waits may still be in a callback.
    main.lock.lock();
    main.lock.unlock();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_threaded_mainloop_lock(main: *const MainLoop) {
    unsafe { &*main }.lock.lock();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_threaded_mainloop_unlock(main: *const MainLoop) {
    unsafe { &*main }.unlock();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_threaded_mainloop_wait(main: *const MainLoop) {
    unsafe { &*main }.wait();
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
    unsafe { Arc::from_raw(context) }.unlink();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_context_connect(
    context: *const Context,
    _server: *const c_char,
    _flags: c_int,
    _spawn: *const c_void,
) -> c_int {
    let context = unsafe { shared(context) };
    if context.state.load(SeqCst) != 0 {
        return context.refuse(ERR_BAD_STATE);
    }
    if std::env::var_os(link::SOCKET_VAR).is_none() {
        let result = context.refuse(ERR_CONNECTION_REFUSED);
        context.set_state(CONTEXT_FAILED);
        return result;
    }
    context.state.store(CONTEXT_CONNECTING, SeqCst);
    let ready = context.clone();
    context.post(None, None, move || ready.set_state(CONTEXT_READY));
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_context_disconnect(context: *const Context) {
    let context = unsafe { shared(context) };
    if matches!(context.state.load(SeqCst), CONTEXT_CONNECTING | CONTEXT_READY) {
        context.set_state(CONTEXT_TERMINATED);
    }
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
    if !context.is_ready() {
        context.refuse(ERR_BAD_STATE);
        return ptr::null();
    }
    context.clone().operation(None, move || {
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
        let changed = context.clone();
        context.post(None, None, move || {
            let callback = *changed.on_event.lock().unwrap();
            if let Some((notify, data)) = callback {
                let data = data as *mut c_void;
                notify(Arc::as_ptr(&changed), EVENT_SINK_INPUT_CHANGE, index, data);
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
    if !context.is_ready() {
        context.refuse(ERR_BAD_STATE);
        return ptr::null();
    }
    context.clone().operation(None, move || {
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
        context.refuse(ERR_INVALID);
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
            gain: 1.0,
            sink_latency: 0,
            link: None,
            input: Vec::new(),
            message: Vec::new(),
        }),
        receiver: Mutex::default(),
        timing: Mutex::default(),
        on_state: Mutex::default(),
        on_started: Mutex::default(),
        on_underflow: Mutex::default(),
    });
    context.streams.lock().unwrap().push(Arc::downgrade(&stream));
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
    unsafe { Arc::from_raw(stream) }.unlink();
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
    if stream.state.load(SeqCst) != 0 || !stream.context.is_ready() {
        return stream.context.refuse(ERR_BAD_STATE);
    }
    {
        let mut sound = stream.sound();
        let requested = unsafe { attributes.as_ref() }.map_or(INVALID, |a| a.tlength);
        let default = stream.spec.rate as usize * DEFAULT_BUFFER.as_millis() as usize / 1000;
        sound.target = match requested {
            INVALID | 0 => default * stream.frame,
            bytes => (bytes as usize).clamp(MIN_BUFFER_FRAMES * stream.frame, MAX_WAITING),
        };
        sound.corked = flags & STREAM_START_CORKED != 0;
        if let Some(volume) = unsafe { volume.as_ref() } {
            sound.volume = unsafe { pa_cvolume_avg(volume) };
        }
    }
    stream.state.store(STREAM_CREATING, SeqCst);
    stream.post(|stream| match stream.open() {
        Ok(()) => stream.set_state(STREAM_READY),
        Err(_) => {
            stream.context.refuse(ERR_CONNECTION_REFUSED);
            stream.set_state(STREAM_FAILED);
        }
    });
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_stream_disconnect(stream: *const Stream) -> c_int {
    let stream = unsafe { shared(stream) };
    if stream.state.load(SeqCst) != STREAM_CREATING && stream.sound().link.is_none() {
        return stream.context.refuse(ERR_BAD_STATE);
    }
    stream.close();
    stream.post(|stream| stream.set_state(STREAM_TERMINATED));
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
    let sound = stream.sound();
    if sound.link.is_none() {
        stream.context.refuse(ERR_BAD_STATE);
        return usize::MAX;
    }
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
    let stream = unsafe { shared(stream) };
    let mut sound = stream.sound();
    if sound.link.is_none() {
        return stream.context.refuse(ERR_BAD_STATE);
    }
    if !length.is_multiple_of(stream.frame) || offset != 0 || seek != 0 {
        return stream.context.refuse(ERR_INVALID);
    }
    let kept = length.min(MAX_WAITING - sound.waiting.len());
    if kept > 0 {
        sound.waiting.extend(unsafe { std::slice::from_raw_parts(data.cast::<u8>(), kept) });
        sound.written += kept as i64;
        stream.send(&mut sound);
    }
    drop(sound);
    if let Some(free) = free {
        free(data.cast_mut());
    }
    0
}

/// Runs `change` at once and reports back from the main loop, as if a sound server had answered.
fn stream_operation(
    stream: Arc<Stream>,
    change: impl FnOnce(&mut Sound),
    callback: Option<StreamSuccess>,
    data: *mut c_void,
) -> *const Operation {
    let mut sound = stream.sound();
    if sound.link.is_none() {
        stream.context.refuse(ERR_BAD_STATE);
        return ptr::null();
    }
    change(&mut sound);
    drop(sound);
    let data = data as usize;
    let context = stream.context.clone();
    context.operation(Some(stream.index), move || {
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
    let change = |sound: &mut Sound| {
        sound.corked = corked != 0;
        stream.control(sound, if corked != 0 { link::CORK } else { link::UNCORK });
        stream.send(sound);
    };
    stream_operation(stream.clone(), change, callback, data)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_stream_flush(
    stream: *const Stream,
    callback: Option<StreamSuccess>,
    data: *mut c_void,
) -> *const Operation {
    let stream = unsafe { shared(stream) };
    let change = |sound: &mut Sound| {
        sound.written -= sound.waiting.len() as i64;
        sound.waiting.clear();
        sound.playing = false;
        stream.control(sound, link::FLUSH);
    };
    stream_operation(stream.clone(), change, callback, data)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_stream_update_timing_info(
    stream: *const Stream,
    callback: Option<StreamSuccess>,
    data: *mut c_void,
) -> *const Operation {
    stream_operation(unsafe { shared(stream) }, |_| {}, callback, data)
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
    if !operation.is_null() {
        drop(unsafe { Arc::from_raw(operation) });
    }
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
