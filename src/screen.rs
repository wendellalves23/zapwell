//! Screen capture for sharing the screen in a group call.
//!
//! The platforms differ more here than they do for a camera: Linux asks the
//! desktop portal which monitor or window to share and receives it through
//! PipeWire, Windows captures a window through WGC, and macOS captures through
//! ScreenCaptureKit. `scap` is the one crate behind all three, so this module
//! keeps the parts a call needs: one reader thread that owns the capturer,
//! conversion to YUV 4:2:0 at the stage's size, pacing at 25 frames a second,
//! and a clear reason when the machine refuses.
//!
//! The capturer is built and read on its own thread, so a platform object that
//! is not `Send` never crosses threads. A source that cannot start sends its
//! reason back; a source that panics (the Linux portal stack does on a refused
//! request) is caught and mapped to a reason rather than taking the process
//! down with it.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::camera::{self, Pixel, Read};

/// The rate the reader paces its frames at. The call's encoder may send fewer.
pub(crate) const FPS: u32 = 25;
/// How long the portal may wait for a person to choose, plus the first frame.
const STARTUP: Duration = Duration::from_secs(60);
/// How long a stopping reader is waited for before its thread is left to end.
const RELEASE: Duration = Duration::from_millis(500);

/// A screen capture already running in this process.
///
/// The Linux PipeWire engine keeps process-wide state, so two capturers in one
/// process would interfere. A second start while the first is opening or
/// running is refused instead.
static CAPTURING: AtomicBool = AtomicBool::new(false);

/// Why this side could not capture the screen, in terms the call can explain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ScreenFailure {
    /// The system is older than ScreenCaptureKit, or offers no other capture API.
    Unsupported,
    /// macOS has not been given Screen Recording permission.
    PermissionDenied,
    /// The person dismissed the system's screen picker.
    Cancelled,
    /// Another screen capture is already open in this process.
    Busy,
    /// Anything else, in words safe to show; never frame contents.
    Failed(String),
}

impl ScreenFailure {
    /// What the call screen says, with the place to fix a missing permission.
    pub(crate) fn message(&self) -> String {
        match self {
            Self::Unsupported => "This computer cannot share its screen with ZapWell.".to_owned(),
            Self::PermissionDenied => permission_message().to_owned(),
            Self::Cancelled => {
                "Screen sharing was cancelled in the system's screen picker.".to_owned()
            }
            Self::Busy => "The screen is already being captured.".to_owned(),
            Self::Failed(detail) => format!("The screen could not be captured: {detail}"),
        }
    }

    /// Reads the panic the Linux portal stack raises when its request is
    /// refused. The payload itself is never logged: it can name a monitor or a
    /// window title, which is the reader's own screen.
    fn from_panic(payload: Box<dyn std::any::Any + Send>) -> Self {
        let said = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or_default();
        if said.contains("User cancelled") || said.contains("ended in some other way") {
            Self::Cancelled
        } else if said.to_ascii_lowercase().contains("permission") {
            Self::PermissionDenied
        } else {
            Self::Failed("the system's screen picker failed".to_owned())
        }
    }

    fn from_build(error: scap::capturer::CapturerBuildError) -> Self {
        match error {
            scap::capturer::CapturerBuildError::NotSupported => Self::Unsupported,
            scap::capturer::CapturerBuildError::PermissionNotGranted => Self::PermissionDenied,
            scap::capturer::CapturerBuildError::Backend(detail) => {
                let said = detail.to_ascii_lowercase();
                if said.contains("cancel") {
                    Self::Cancelled
                } else if said.contains("permission") || said.contains("denied") {
                    Self::PermissionDenied
                } else {
                    Self::Failed(detail)
                }
            }
        }
    }
}

/// The message for a missing screen-capture permission, in terms of the platform that gates it.
fn permission_message() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Screen sharing needs permission. Allow ZapWell in System Settings > Privacy & Security \
         > Screen Recording, then try again."
    }
    #[cfg(not(target_os = "macos"))]
    {
        "Screen sharing needs permission from the system. Allow screen capture for ZapWell, then \
         try again."
    }
}

/// Whether this platform can capture a screen at all.
pub(crate) fn supported() -> bool {
    catch_unwind(scap::is_supported).unwrap_or(false)
}

/// Whether this process has been allowed to capture the screen.
pub(crate) fn has_permission() -> bool {
    catch_unwind(scap::has_permission).unwrap_or(false)
}

/// Asks the system for permission. On macOS this opens the permission prompt or
/// its System Settings pane; elsewhere there is nothing to ask.
#[cfg(target_os = "macos")]
pub(crate) fn request_permission() -> bool {
    catch_unwind(scap::request_permission).unwrap_or(false)
}

/// The source's first answer: the frame size, or why it never came up.
type Ready = Result<(usize, usize), ScreenFailure>;
/// The first answer, sent once by whichever side gets there first.
type ReadySender = Mutex<Option<mpsc::SyncSender<Ready>>>;

/// One converted frame, ready for the call's encoder.
struct Frame {
    /// The size the frame was converted at, both sides even.
    size: (usize, usize),
    /// Y, then U, then V, tightly packed at `size`.
    i420: Vec<u8>,
    /// When the capturer handed it over, before conversion.
    captured: Instant,
}

/// One open screen capture, read on a thread of its own.
pub(crate) struct Source {
    /// The newest frame's size: a display whose resolution changes mid-share
    /// changes it.
    size: (usize, usize),
    frames: mpsc::Receiver<Frame>,
    /// A frame let go by [`Source::drain`], returned before the channel's next.
    pending: Option<Frame>,
    stop: Arc<AtomicBool>,
    done: mpsc::Receiver<()>,
}

impl Source {
    /// Opens the screen the system offers at 25 frames a second, and waits for
    /// the first picture so a share is never announced with no source behind it.
    pub(crate) fn open() -> Result<Self, ScreenFailure> {
        if CAPTURING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(ScreenFailure::Busy);
        }
        let (ready, started) = mpsc::sync_channel::<Ready>(1);
        let ready = Arc::new(Mutex::new(Some(ready)));
        let (frames, received) = mpsc::sync_channel::<Frame>(2);
        let stop = Arc::new(AtomicBool::new(false));
        let (done, finished) = mpsc::channel::<()>();
        let worker_stop = Arc::clone(&stop);
        let worker_ready = Arc::clone(&ready);
        let spawned = std::thread::Builder::new()
            .name("zapwell-screen".to_owned())
            .spawn(move || {
                let _busy = Busy;
                let result = catch_unwind(AssertUnwindSafe(|| {
                    read_screen(&worker_ready, frames, &worker_stop);
                }));
                if let Err(payload) = result {
                    // A panic before the first picture is a source that never
                    // started; after it, the closed channel says the share ended.
                    send_ready(&worker_ready, Err(ScreenFailure::from_panic(payload)));
                }
                let _ = done.send(());
            });
        if let Err(error) = spawned {
            CAPTURING.store(false, Ordering::Release);
            return Err(ScreenFailure::Failed(format!(
                "the screen reader could not start: {error}"
            )));
        }
        match started.recv_timeout(STARTUP) {
            Ok(Ok(size)) => Ok(Self {
                size,
                frames: received,
                pending: None,
                stop,
                done: finished,
            }),
            Ok(Err(failure)) => {
                stop.store(true, Ordering::Release);
                Err(failure)
            }
            Err(_) => {
                stop.store(true, Ordering::Release);
                Err(ScreenFailure::Failed(
                    "the screen did not start in time".to_owned(),
                ))
            }
        }
    }

    /// The newest frame's size.
    pub(crate) fn size(&self) -> (usize, usize) {
        self.size
    }

    pub(crate) fn fps(&self) -> u32 {
        FPS
    }

    /// Waits for the next frame and writes it at `size` as YUV 4:2:0.
    pub(crate) fn read(&mut self, out: &mut [u8], size: (usize, usize)) -> Read {
        match self.next() {
            Some(frame) => {
                self.size = frame.size;
                camera::scale_i420(&frame.i420, frame.size, out, size);
                Read::Frame(frame.captured)
            }
            None => Read::Ended,
        }
    }

    /// Waits for the next frame and lets it go: a rate step that sends fewer
    /// frames still has to dequeue them.
    pub(crate) fn skip(&mut self) -> Read {
        match self.next() {
            Some(frame) => {
                self.size = frame.size;
                Read::Frame(frame.captured)
            }
            None => Read::Ended,
        }
    }

    /// Keeps only the newest frame already waiting. A staged capture can wait
    /// seconds while signaling opens the gate, and the frames from before it
    /// are not the picture the call is about to send.
    pub(crate) fn drain(&mut self) {
        while let Ok(frame) = self.frames.try_recv() {
            self.pending = Some(frame);
        }
    }

    fn next(&mut self) -> Option<Frame> {
        self.pending.take().or_else(|| self.frames.recv().ok())
    }

    /// Stops the reader and waits briefly for the capturer to be released.
    ///
    /// A portal request already waiting for someone to choose cannot be interrupted by this
    /// side; the reader lingers until the picker answers or the stream errors, and a new capture
    /// reports [`ScreenFailure::Busy`] until it does. The call stops waiting for it long before
    /// that, and only the reader's own thread waits here.
    pub(crate) fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.done.recv_timeout(RELEASE);
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

/// Holds the process-wide capture slot until the reader thread ends.
struct Busy;

impl Drop for Busy {
    fn drop(&mut self) {
        CAPTURING.store(false, Ordering::Release);
    }
}

/// Sends the source's first answer once, whichever side gets there first.
fn send_ready(ready: &ReadySender, answer: Ready) {
    let sender = ready
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    if let Some(sender) = sender {
        let _ = sender.send(answer);
    }
}

/// Builds the platform capturer and starts it. Blocking; runs on the reader thread.
fn open_capturer() -> Result<scap::capturer::Capturer, ScreenFailure> {
    if !supported() {
        return Err(ScreenFailure::Unsupported);
    }
    if !has_permission() {
        // macOS is the only platform that gates this. Ask once: this is what
        // opens the permission prompt or its Settings pane, and the call screen
        // then says where the switch is.
        #[cfg(target_os = "macos")]
        let _ = request_permission();
        return Err(ScreenFailure::PermissionDenied);
    }
    let options = scap::capturer::Options {
        fps: FPS,
        show_cursor: true,
        show_highlight: false,
        // The main display on Windows and macOS. Linux ignores this and lets
        // the portal's picker decide which monitor or window is shared.
        target: None,
        crop_area: None,
        output_type: scap::frame::FrameType::BGRAFrame,
        output_resolution: scap::capturer::Resolution::_720p,
        excluded_targets: None,
        captures_audio: false,
        exclude_current_process_audio: false,
    };
    let mut capturer =
        scap::capturer::Capturer::build(options).map_err(ScreenFailure::from_build)?;
    capturer.start_capture();
    Ok(capturer)
}

/// Reads frames until the capture ends, converts the ones sent, and drops the
/// early ones before they cost a conversion.
fn read_screen(ready: &ReadySender, frames: mpsc::SyncSender<Frame>, stop: &AtomicBool) {
    let mut capturer = match catch_unwind(AssertUnwindSafe(open_capturer)) {
        Ok(Ok(capturer)) => capturer,
        Ok(Err(failure)) => {
            send_ready(ready, Err(failure));
            return;
        }
        Err(payload) => {
            send_ready(ready, Err(ScreenFailure::from_panic(payload)));
            return;
        }
    };
    // The first picture is the one that proves the stream is real; it is also
    // where a display's true size is first known.
    let (first, started_at) = loop {
        if stop.load(Ordering::Acquire) {
            capturer.stop_capture();
            return;
        }
        let raw = match capturer.get_next_frame() {
            Ok(frame) => frame,
            Err(_) => {
                send_ready(
                    ready,
                    Err(ScreenFailure::Failed(
                        "the screen stream ended before its first picture".to_owned(),
                    )),
                );
                capturer.stop_capture();
                return;
            }
        };
        let captured = Instant::now();
        if let Some(frame) = convert(raw, captured) {
            break (frame, captured);
        }
    };
    let size = first.size;
    send_ready(ready, Ok(size));
    if frames.try_send(first).is_err() {
        capturer.stop_capture();
        return;
    }
    let mut pacer = Pacer::new(FPS);
    pacer.sent_at(started_at);
    loop {
        if stop.load(Ordering::Acquire) {
            break;
        }
        let raw = match capturer.get_next_frame() {
            Ok(frame) => frame,
            // The stream ended: the call sees the channel close and stops the
            // share the same way it stops a camera that was unplugged.
            Err(_) => break,
        };
        let captured = Instant::now();
        if !pacer.due(captured) {
            continue;
        }
        let Some(frame) = convert(raw, captured) else {
            continue;
        };
        match frames.try_send(frame) {
            Ok(()) => {}
            // The call is behind: the frame is dropped, which is what a screen
            // share should do rather than hold the capture thread.
            Err(mpsc::TrySendError::Full(_)) => {}
            Err(mpsc::TrySendError::Disconnected(_)) => break,
        }
    }
    capturer.stop_capture();
}

/// Paces a source that may deliver more often than the call sends.
///
/// The next frame is due at a fixed step from the previous due time, not from
/// when a frame happened to arrive, so a 60 Hz source yields 25 frames a second
/// rather than 30 or 20 depending on where the samples land. A source that
/// falls far behind is resynchronised instead of bursting to catch up.
struct Pacer {
    interval: Duration,
    next: Option<Instant>,
}

impl Pacer {
    fn new(fps: u32) -> Self {
        Self {
            interval: Duration::from_secs_f64(1.0 / f64::from(fps.max(1))),
            next: None,
        }
    }

    /// Notes that the first frame has just been sent.
    fn sent_at(&mut self, at: Instant) {
        self.next = Some(at + self.interval);
    }

    /// Whether a frame received at `now` is the one due next.
    fn due(&mut self, now: Instant) -> bool {
        if let Some(next) = self.next
            && now < next
        {
            return false;
        }
        let next = self.next.map_or(now + self.interval, |next| {
            let stepped = next + self.interval;
            if stepped < now {
                now + self.interval
            } else {
                stepped
            }
        });
        self.next = Some(next);
        true
    }
}

/// Converts one captured picture to YUV 4:2:0 at the stage's size, never upscaling.
fn convert(frame: scap::frame::Frame, captured: Instant) -> Option<Frame> {
    let frame = match frame {
        scap::frame::Frame::Video(frame) => frame,
        // No audio is requested; a stray audio frame is not a picture.
        scap::frame::Frame::Audio(_) => return None,
    };
    use scap::frame::VideoFrame;
    let (size, picture) = match &frame {
        VideoFrame::BGR0(frame) => (
            (frame.width, frame.height),
            convert_packed(&frame.data, frame.width, frame.height, Pixel::Bgr),
        ),
        VideoFrame::BGRx(frame) => (
            (frame.width, frame.height),
            convert_packed(&frame.data, frame.width, frame.height, Pixel::Bgrx),
        ),
        VideoFrame::XBGR(frame) => (
            (frame.width, frame.height),
            convert_packed(&frame.data, frame.width, frame.height, Pixel::Xbgr),
        ),
        VideoFrame::RGB(frame) => (
            (frame.width, frame.height),
            convert_packed(&frame.data, frame.width, frame.height, Pixel::Rgb),
        ),
        VideoFrame::RGBx(frame) => (
            (frame.width, frame.height),
            convert_packed(&frame.data, frame.width, frame.height, Pixel::Rgbx),
        ),
        VideoFrame::BGRA(frame) => (
            (frame.width, frame.height),
            convert_packed(&frame.data, frame.width, frame.height, Pixel::Bgra),
        ),
        VideoFrame::YUVFrame(frame) => {
            let (width, height) = (frame.width, frame.height);
            (
                (width, height),
                yuv_to_nv12(frame).and_then(|data| {
                    let (width, height) = (width.max(0) as usize, height.max(0) as usize);
                    camera::to_i420(Pixel::Nv12, &data, width, height)
                }),
            )
        }
    };
    let (width, height) = (size.0.max(0) as usize, size.1.max(0) as usize);
    let picture = picture?;
    let target = camera::fit_even((width, height), camera::STAGE_PICTURE);
    let (target_w, target_h) = target;
    let mut i420 = vec![0; target_w * target_h * 3 / 2];
    picture.scale_into(target, &mut i420);
    Some(Frame {
        size: target,
        i420,
        captured,
    })
}

/// Converts one packed picture at its own size; `None` for a short buffer.
fn convert_packed(data: &[u8], width: i32, height: i32, pixel: Pixel) -> Option<camera::I420> {
    if width <= 0 || height <= 0 {
        return None;
    }
    camera::to_i420(pixel, data, width as usize, height as usize)
}

/// Lays a ScreenCaptureKit YUV frame out as NV12 for the shared converter.
fn yuv_to_nv12(frame: &scap::frame::YUVFrame) -> Option<Vec<u8>> {
    let (width, height) = (frame.width, frame.height);
    if width <= 0 || height <= 0 {
        return None;
    }
    let (width, height) = (width as usize, height as usize);
    let luma_stride = usize::try_from(frame.luminance_stride).ok()?;
    let chroma_stride = usize::try_from(frame.chrominance_stride).ok()?;
    if luma_stride < width || chroma_stride < width || !height.is_multiple_of(2) {
        return None;
    }
    let mut nv12 = vec![0; width * height + width * (height / 2)];
    for row in 0..height {
        let from = row * luma_stride;
        nv12[row * width..(row + 1) * width]
            .copy_from_slice(frame.luminance_bytes.get(from..from + width)?);
    }
    let luma_len = width * height;
    for row in 0..height / 2 {
        let from = row * chroma_stride;
        let to = luma_len + row * width;
        nv12[to..to + width].copy_from_slice(frame.chrominance_bytes.get(from..from + width)?);
    }
    Some(nv12)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_packed_frame_converts_in_its_own_byte_order() {
        // The same grey pixel in each layout the platform backends can hand over.
        let rgb = [30, 20, 10, 30, 20, 10, 30, 20, 10, 30, 20, 10];
        let expected = camera::to_i420(Pixel::Rgb, &rgb, 2, 2).expect("a 2x2 picture");
        for (pixel, data) in [
            (Pixel::Rgbx, [30, 20, 10, 0].repeat(4)),
            (Pixel::Bgrx, [10, 20, 30, 0].repeat(4)),
            // xBGR names padding first, then blue, green, red.
            (Pixel::Xbgr, [0, 10, 20, 30].repeat(4)),
            (Pixel::Bgra, [10, 20, 30, 255].repeat(4)),
            (Pixel::Bgr, [10, 20, 30].repeat(4)),
        ] {
            let picture = camera::to_i420(pixel, &data, 2, 2).expect("a 2x2 picture");
            assert_eq!(picture, expected, "{pixel:?}");
        }
    }

    #[test]
    fn pacing_sends_twenty_five_frames_from_a_sixty_hertz_source() {
        let start = Instant::now();
        let mut pacer = Pacer::new(FPS);
        pacer.sent_at(start);
        let mut sent = 1;
        for tick in 1..=60 {
            let now = start + Duration::from_secs_f64(f64::from(tick) / 60.0);
            if pacer.due(now) {
                sent += 1;
            }
        }
        assert!((24..=26).contains(&sent), "{sent} frames in a second");
    }

    #[test]
    fn pacing_sends_every_frame_of_a_twenty_five_hertz_source() {
        let start = Instant::now();
        let mut pacer = Pacer::new(FPS);
        pacer.sent_at(start);
        let mut sent = 1;
        for tick in 1..=25 {
            let now = start + Duration::from_secs_f64(f64::from(tick) / 25.0);
            if pacer.due(now) {
                sent += 1;
            }
        }
        assert!((24..=26).contains(&sent), "{sent} frames in a second");
    }

    #[test]
    fn the_refusals_name_the_place_to_fix_them() {
        let permission = ScreenFailure::PermissionDenied.message();
        assert!(permission.contains("permission"));
        #[cfg(target_os = "macos")]
        assert!(permission.contains("System Settings > Privacy & Security > Screen Recording"));
        #[cfg(not(target_os = "macos"))]
        assert!(!permission.contains("macOS") && !permission.contains("System Settings"));
        let cancelled = ScreenFailure::Cancelled.message();
        assert!(cancelled.contains("screen picker"));
        assert!(
            ScreenFailure::Unsupported
                .message()
                .contains("cannot share")
        );
        assert!(ScreenFailure::Busy.message().contains("already"));
    }

    #[test]
    fn a_refused_portal_is_not_mistaken_for_a_technical_failure() {
        let cancelled = ScreenFailure::from_panic(Box::new(
            "Failed to get screencast stream: User cancelled the interaction",
        ));
        assert_eq!(cancelled, ScreenFailure::Cancelled);
        let ended = ScreenFailure::from_panic(Box::new(
            "The user interaction was ended in some other way".to_owned(),
        ));
        assert_eq!(ended, ScreenFailure::Cancelled);
        let generic = ScreenFailure::from_panic(Box::new("something unexpected"));
        assert!(matches!(generic, ScreenFailure::Failed(_)));
    }

    #[test]
    fn a_screen_smaller_than_the_stage_is_not_upscaled() {
        let frame =
            scap::frame::Frame::Video(scap::frame::VideoFrame::BGRA(scap::frame::BGRAFrame {
                display_time: std::time::SystemTime::now(),
                width: 640,
                height: 360,
                data: [20, 20, 20, 255].repeat(640 * 360),
            }));
        let converted = convert(frame, Instant::now()).expect("a picture");
        assert_eq!(converted.size, (640, 360));
        assert_eq!(
            converted.i420.len(),
            640 * 360 + 2 * (320 * 180),
            "one YUV picture at the source size"
        );
    }
}
