//! Microphone capture with an Audio Queue. The queue converts whatever the input device delivers to what the
//! recognizer wants (16 kHz mono floats), and hands buffers to a callback on its own thread, which forwards them to
//! the dictation in progress and publishes the level for the overlay.
//!
//! By default a queue lives for one recording: it binds to the input device that is the default at that moment (so
//! plugging in a headset just works), and the microphone is open, with its indicator lit, only while recording.
//! With "Keep Microphone Ready" the queue stays open between dictations and remembers the last 0.45 s, which are
//! handed to the next dictation so its first syllable is never lost while the device starts.

use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use objc2_audio_toolbox::{
    AudioQueueAllocateBuffer, AudioQueueBufferRef, AudioQueueDispose, AudioQueueEnqueueBuffer, AudioQueueNewInput, AudioQueueRef, AudioQueueStart, AudioQueueStop,
};
use objc2_core_audio_types::{kAudioFormatFlagIsFloat, kAudioFormatFlagIsPacked, kAudioFormatLinearPCM, AudioStreamBasicDescription, AudioStreamPacketDescription, AudioTimeStamp};
use tinyflow_core::recording::PreRoll;
use tinyflow_core::{anim, AudioSender};

const SAMPLE_RATE: f64 = 16_000.0;
/// 40 ms per buffer: one recognizer frame, and a level reading often enough for the bars to follow the voice.
const BUFFER_BYTES: u32 = 640 * 4;
const BUFFERS: usize = 4;

/// Where the audio goes: to the dictation in progress, or (between dictations, if asked) into the pre-roll.
struct Route {
    sender: Option<AudioSender>,
    pre_roll: PreRoll,
    keep_pre_roll: bool,
}

struct Ctx {
    active: AtomicBool,
    route: Mutex<Route>,
    level: Arc<AtomicU32>,
    born: Instant,
    /// When the newest buffer arrived (ms after `born`).
    last_buffer_ms: AtomicU64,
}

/// Contexts of closed queues, kept a few seconds in case the queue's thread is still inside a callback when the
/// queue is disposed.
static RETIRED: Mutex<Vec<(Instant, SendPtr)>> = Mutex::new(Vec::new());

struct SendPtr(*mut Ctx);
// SAFETY: the pointer is only ever turned back into a Box and dropped; Ctx itself is Send + Sync.
unsafe impl Send for SendPtr {}

pub struct Recorder {
    queue: AudioQueueRef,
    ctx: *mut Ctx,
}

unsafe extern "C-unwind" fn on_input(user: *mut c_void, queue: AudioQueueRef, buffer: AudioQueueBufferRef, _start: NonNull<AudioTimeStamp>, _packets: u32, _desc: *const AudioStreamPacketDescription) {
    // SAFETY: `user` is the Ctx given to AudioQueueNewInput, alive until well after the queue is disposed; the
    // buffer belongs to the queue and holds `mAudioDataByteSize` bytes of the float format asked for.
    unsafe {
        let ctx = &*(user as *const Ctx);
        if !ctx.active.load(Ordering::Acquire) {
            return;
        }
        let b = &*buffer;
        let n = b.mAudioDataByteSize as usize / 4;
        if n > 0 {
            let samples = std::slice::from_raw_parts(b.mAudioData.as_ptr() as *const f32, n);
            ctx.level.store(anim::rms(samples).to_bits(), Ordering::Relaxed);
            ctx.last_buffer_ms.store(ctx.born.elapsed().as_millis() as u64, Ordering::Relaxed);
            if let Ok(mut route) = ctx.route.lock() {
                match &route.sender {
                    Some(sender) => sender.push(samples),
                    None if route.keep_pre_roll => route.pre_roll.push(samples),
                    None => {}
                }
            }
        }
        AudioQueueEnqueueBuffer(queue, buffer, 0, ptr::null());
    }
}

impl Recorder {
    /// Opens the default input device. Nothing is forwarded until [`Recorder::attach`]; with `keep_pre_roll` the
    /// newest audio is remembered meanwhile. The newest buffer's RMS goes to `level` (f32 bits).
    pub fn open(level: Arc<AtomicU32>, keep_pre_roll: bool) -> Result<Recorder, String> {
        purge_retired();
        let format = AudioStreamBasicDescription {
            mSampleRate: SAMPLE_RATE,
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
            mBytesPerPacket: 4,
            mFramesPerPacket: 1,
            mBytesPerFrame: 4,
            mChannelsPerFrame: 1,
            mBitsPerChannel: 32,
            mReserved: 0,
        };
        let ctx = Box::into_raw(Box::new(Ctx {
            active: AtomicBool::new(true),
            route: Mutex::new(Route { sender: None, pre_roll: PreRoll::default(), keep_pre_roll }),
            level,
            born: Instant::now(),
            last_buffer_ms: AtomicU64::new(0),
        }));
        let mut queue: AudioQueueRef = ptr::null_mut();
        // SAFETY: plain C calls with valid pointers; a null run loop makes the queue call back on its own thread.
        unsafe {
            let fail = |what: &str, status: i32, queue: AudioQueueRef| -> String {
                if !queue.is_null() {
                    AudioQueueDispose(queue, true);
                }
                retire(ctx);
                format!("{what} failed ({status})")
            };
            let st = AudioQueueNewInput(NonNull::from(&format), Some(on_input), ctx.cast(), None, None, 0, NonNull::from(&mut queue));
            if st != 0 || queue.is_null() {
                return Err(fail("opening the microphone", st, ptr::null_mut()));
            }
            for _ in 0..BUFFERS {
                let mut buf: AudioQueueBufferRef = ptr::null_mut();
                let st = AudioQueueAllocateBuffer(queue, BUFFER_BYTES, NonNull::from(&mut buf));
                if st != 0 || buf.is_null() {
                    return Err(fail("allocating audio buffers", st, queue));
                }
                let st = AudioQueueEnqueueBuffer(queue, buf, 0, ptr::null());
                if st != 0 {
                    return Err(fail("queueing audio buffers", st, queue));
                }
            }
            let st = AudioQueueStart(queue, ptr::null());
            if st != 0 {
                return Err(fail("starting the microphone", st, queue));
            }
        }
        Ok(Recorder { queue, ctx })
    }

    fn ctx(&self) -> &Ctx {
        // SAFETY: the context lives until after this Recorder is dropped.
        unsafe { &*self.ctx }
    }

    /// Sends the audio to a dictation from now on, starting with what was heard just before (if kept).
    pub fn attach(&self, sender: AudioSender) {
        if let Ok(mut route) = self.ctx().route.lock() {
            let before = route.pre_roll.take();
            if !before.is_empty() {
                sender.push(&before);
            }
            route.sender = Some(sender);
        }
    }

    /// The dictation is over; audio already delivered stays with it.
    pub fn detach(&self) {
        if let Ok(mut route) = self.ctx().route.lock() {
            route.sender = None;
            route.pre_roll.clear();
        }
    }

    /// A queue that has stopped delivering (its device went away, the Mac slept): open a new one instead.
    pub fn stalled(&self) -> bool {
        let c = self.ctx();
        let now = c.born.elapsed().as_millis() as u64;
        now > 1500 && now.saturating_sub(c.last_buffer_ms.load(Ordering::Relaxed)) > 1000
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        // SAFETY: the queue and context were created in `open` and are released exactly once, here.
        unsafe {
            (*self.ctx).active.store(false, Ordering::Release);
            AudioQueueStop(self.queue, true);
            AudioQueueDispose(self.queue, true);
        }
        retire(self.ctx);
    }
}

fn retire(ctx: *mut Ctx) {
    // SAFETY: `ctx` came from Box::into_raw and is not used by this module again.
    unsafe { (*ctx).active.store(false, Ordering::Release) };
    RETIRED.lock().unwrap().push((Instant::now(), SendPtr(ctx)));
}

fn purge_retired() {
    let mut r = RETIRED.lock().unwrap();
    r.retain(|(at, p)| {
        let old = at.elapsed() > Duration::from_secs(5);
        if old {
            // SAFETY: created by Box::into_raw; the queue it served was disposed seconds ago.
            drop(unsafe { Box::from_raw(p.0) });
        }
        !old
    });
}
