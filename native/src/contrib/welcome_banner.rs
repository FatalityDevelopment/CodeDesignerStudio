//! The animated FATALITY Development banner on the Welcome page (`F:\CraftWork\web-intro`): the intro plays once,
//! then the seamless 6 s loop repeats. Its frames are decoded one at a time on a thread of their own and handed
//! over as they are due, and only while the page is drawn: a hidden page takes no frames, so the thread waits and
//! costs nothing. GPUI's own GIF playback would hold every frame and redraw the window at the display's rate.

use std::{
    io::Cursor,
    sync::{Arc, Condvar, Mutex, Weak},
    time::{Duration, Instant},
};

use futures::{StreamExt, channel::mpsc};
use gpui_kit::{App, Context, RenderImage};
use image::{AnimationDecoder, Frame, RgbaImage, codecs::gif::GifDecoder, imageops};

/// How large the page draws it at most, in points (the pictures are 720 by 405).
pub const WIDTH: f32 = 224.;
pub const HEIGHT: f32 = 126.;

static INTRO: &[u8] = include_bytes!("../../assets/fatality-banner-intro.gif");
static LOOP: &[u8] = include_bytes!("../../assets/fatality-banner-loop.gif");

/// The frame the page draws next, and whether it took the last one.
#[derive(Default)]
struct Slot {
    frame: Option<Arc<RenderImage>>,
    taken: bool,
    /// The size frames are made at, in pixels (the banner's size times the display's scale).
    size: (u32, u32),
}

type Shared = Arc<(Mutex<Slot>, Condvar)>;

pub struct Banner {
    shared: Shared,
    /// What the page draws now.
    pub current: Option<Arc<RenderImage>>,
    /// How wide the page last drew it, in points (narrower than [`WIDTH`] in a narrow editor).
    pub drawn_width: std::rc::Rc<std::cell::Cell<f32>>,
}

/// One GIF's frames, decoded as they are asked for.
fn frames(bytes: &'static [u8]) -> Option<impl Iterator<Item = Frame>> {
    let decoder = GifDecoder::new(Cursor::new(bytes)).ok()?;
    Some(decoder.into_frames().map_while(Result::ok))
}

/// A frame made at the size it is drawn (GPUI draws an image without smoothing), in GPUI's BGRA order.
fn render_frame(frame: RgbaImage, size: (u32, u32)) -> Arc<RenderImage> {
    let mut rgba = if frame.dimensions() == size || size.0 == 0 {
        frame
    } else {
        imageops::resize(&frame, size.0, size.1, imageops::FilterType::Triangle)
    };
    for px in rgba.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    Arc::new(RenderImage::new(smallvec::smallvec![Frame::new(rgba)]))
}

/// The thread: decodes the intro then the loop forever, each frame when it is due and the page took the last one.
/// It ends when the page is gone.
fn play(shared: Weak<(Mutex<Slot>, Condvar)>, mut wake: mpsc::Sender<()>) {
    let mut intro = frames(INTRO);
    let mut looping = frames(LOOP);
    let mut due = Instant::now();
    loop {
        let next = intro.as_mut().and_then(Iterator::next).or_else(|| {
            intro = None;
            looping.as_mut().and_then(Iterator::next).or_else(|| {
                // The loop ended: from its start again.
                looping = frames(LOOP);
                looping.as_mut().and_then(Iterator::next)
            })
        });
        let Some(next) = next else { return };
        let (numerator, denominator) = next.delay().numer_denom_ms();
        let delay = Duration::from_millis(u64::from(numerator / denominator.max(1)).max(20));
        // Waits for the page to take the frame it has (not at all while the page is hidden: it waits).
        let size = {
            let Some(shared) = shared.upgrade() else {
                return;
            };
            let (lock, ready) = &*shared;
            let mut slot = lock.lock().unwrap();
            while slot.frame.is_some() && !slot.taken {
                let (s, _) = ready.wait_timeout(slot, Duration::from_secs(1)).unwrap();
                slot = s;
                if Arc::strong_count(&shared) == 1 {
                    return;
                }
            }
            slot.size
        };
        let image = render_frame(next.into_buffer(), size);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        due = Instant::now() + delay;
        let Some(shared) = shared.upgrade() else {
            return;
        };
        {
            let mut slot = shared.0.lock().unwrap();
            slot.frame = Some(image);
            slot.taken = false;
        }
        if wake.try_send(()).is_err() && wake.is_closed() {
            return;
        }
    }
}

impl Banner {
    /// Starts playing for the page that owns it: the page redraws when a frame is due.
    pub fn new<T: 'static>(cx: &mut Context<T>) -> Self {
        let shared: Shared = Arc::default();
        let (tx, mut rx) = mpsc::channel(1);
        let weak = Arc::downgrade(&shared);
        std::thread::Builder::new()
            .name("welcome-banner".into())
            .spawn(move || play(weak, tx))
            .ok();
        cx.spawn(async move |this, cx| {
            while rx.next().await.is_some() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            shared,
            current: None,
            drawn_width: std::rc::Rc::new(std::cell::Cell::new(WIDTH)),
        }
    }

    /// Takes the frame that is due (call while drawing), at `scale` pixels per point; the frame it replaces leaves
    /// the GPU's atlas.
    pub fn take(&mut self, scale: f32, cx: &mut App) {
        let width = self.drawn_width.get().clamp(80., WIDTH) * scale;
        let size = (
            width.round() as u32,
            (width * HEIGHT / WIDTH).round() as u32,
        );
        let (lock, ready) = &*self.shared;
        let mut slot = lock.lock().unwrap();
        slot.size = size;
        if !slot.taken
            && let Some(frame) = slot.frame.clone()
        {
            slot.taken = true;
            drop(slot);
            ready.notify_all();
            if let Some(old) = self.current.replace(frame) {
                cx.drop_image(old, None);
            }
        }
    }
}
