//! Types from PulseAudio's public client headers, limited to what Soloist uses.

use std::ffi::{c_char, c_int, c_void};

pub const CHANNELS_MAX: usize = 32;
pub const VOLUME_NORM: u32 = 0x10000;
pub const INVALID: u32 = u32::MAX;

pub const SAMPLE_S16LE: c_int = 3;
pub const SAMPLE_FLOAT32LE: c_int = 5;

pub const CONTEXT_CONNECTING: c_int = 1;
pub const CONTEXT_READY: c_int = 4;
pub const CONTEXT_FAILED: c_int = 5;
pub const CONTEXT_TERMINATED: c_int = 6;

pub const STREAM_CREATING: c_int = 1;
pub const STREAM_READY: c_int = 2;
pub const STREAM_FAILED: c_int = 3;
pub const STREAM_TERMINATED: c_int = 4;

pub const STREAM_START_CORKED: c_int = 1;

pub const OPERATION_RUNNING: c_int = 0;
pub const OPERATION_DONE: c_int = 1;
pub const OPERATION_CANCELLED: c_int = 2;

pub const ERR_INVALID: c_int = 3;
pub const ERR_CONNECTION_REFUSED: c_int = 6;
pub const ERR_BAD_STATE: c_int = 15;

pub const EVENT_SINK_INPUT_CHANGE: c_int = 0x02 | 0x10;

/// Soloist is built with 64-bit time on every platform, including 32-bit ARM.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Timeval {
    pub sec: i64,
    pub usec: i64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SampleSpec {
    pub format: c_int,
    pub rate: u32,
    pub channels: u8,
}

#[repr(C)]
pub struct ChannelMap {
    pub channels: u8,
    pub map: [c_int; CHANNELS_MAX],
}

#[repr(C)]
pub struct Cvolume {
    pub channels: u8,
    pub values: [u32; CHANNELS_MAX],
}

#[repr(C)]
pub struct BufferAttr {
    pub maxlength: u32,
    pub tlength: u32,
    pub prebuf: u32,
    pub minreq: u32,
    pub fragsize: u32,
}

#[repr(C)]
#[derive(Default)]
pub struct TimingInfo {
    pub timestamp: Timeval,
    pub synchronized_clocks: c_int,
    pub sink_usec: u64,
    pub source_usec: u64,
    pub transport_usec: u64,
    pub playing: c_int,
    pub write_index_corrupt: c_int,
    pub write_index: i64,
    pub read_index_corrupt: c_int,
    pub read_index: i64,
    pub configured_sink_usec: u64,
    pub configured_source_usec: u64,
    pub since_underrun: i64,
}

#[repr(C)]
pub struct SinkInputInfo {
    pub index: u32,
    pub name: *const c_char,
    pub owner_module: u32,
    pub client: u32,
    pub sink: u32,
    pub sample_spec: SampleSpec,
    pub channel_map: ChannelMap,
    pub volume: Cvolume,
    pub buffer_usec: u64,
    pub sink_usec: u64,
    pub resample_method: *const c_char,
    pub driver: *const c_char,
    pub mute: c_int,
    pub proplist: *mut c_void,
    pub corked: c_int,
    pub has_volume: c_int,
    pub volume_writable: c_int,
    pub format: *mut c_void,
}
