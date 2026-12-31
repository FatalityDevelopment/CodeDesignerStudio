//! The animated FATALITY Development banner on the Welcome page: the intro plays once, then its loop repeats. The
//! pictures ([`super::welcome_hud`]) are drawn one at a time on a thread of their own, at the size they are shown,
//! and handed over as they are due, and only while the page is drawn: a hidden page takes no pictures, so the thread
//! waits and costs nothing.

use std::{
    sync::{Arc, Condvar, Mutex, Weak},
    time::{Duration, Instant},
};

use futures::{StreamExt, channel::mpsc};
use gpui_kit::{App, Context, RenderImage};
use image::{Frame, RgbaImage};

use super::welcome_hud::{LOOP, Scene};

/// How large the page draws it at most, in points.
pub const WIDTH: f32 = 720.;
pub const HEIGHT: f32 = 405.;

/// How long each picture stays.
const DELAY: Duration = Duration::from_millis(50);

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

/// The thread: draws the intro then the loop forever, each picture when it is due and the page took the last one.
/// It ends when the page is gone.
fn play(shared: Weak<(Mutex<Slot>, Condvar)>, mut wake: mpsc::Sender<()>) {
    let mut scene: Option<Scene> = None;
    let mut time = 0.;
    let mut due = Instant::now();
    loop {
        // Waits for the page to take the frame it has (not at all while the page is hidden: it waits).
        let size = {
            let Some(shared) = shared.upgrade() else {
                return;
            };
            let (lock, ready) = &*shared;
            let mut slot = lock.lock().unwrap();
            while slot.size.0 == 0 || (slot.frame.is_some() && !slot.taken) {
                let (s, _) = ready.wait_timeout(slot, Duration::from_secs(1)).unwrap();
                slot = s;
                if Arc::strong_count(&shared) == 1 {
                    return;
                }
            }
            slot.size
        };
        if scene.as_ref().is_none_or(|s| s.size() != size) {
            scene = Scene::new(size);
        }
        let Some(pixels) = scene.as_ref().and_then(|s| s.draw(time)) else {
            return;
        };
        let Some(picture) = RgbaImage::from_raw(size.0, size.1, pixels) else {
            return;
        };
        let image = Arc::new(RenderImage::new(smallvec::smallvec![Frame::new(picture)]));
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        // The time goes on by what is shown, not by the clock: a page that was hidden goes on where it was.
        due = Instant::now() + DELAY;
        time += DELAY.as_secs_f32();
        if time >= LOOP * 2. {
            time -= LOOP;
        }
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
        if slot.size != size {
            slot.size = size;
            ready.notify_all();
        }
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
