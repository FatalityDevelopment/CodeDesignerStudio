//! The game's sound (Media.Audio, capability `media.audio`): played through Windows' default output while the
//! connected emulator runs, muted until asked for, with a mute button and a volume in the Game view's bar, both remembered. The emulator
//! streams it as it makes it; a thread keeps a little of it waiting (`Queue`) and hands it to the output device in
//! 10 ms blocks. Sound that comes faster than it is played is dropped rather than heard later and later, a pause is
//! silent at once, and an output that goes away is opened again when there is one.

use std::{
    collections::VecDeque,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use futures::future::{AbortHandle, abortable};
use gpui_kit::{
    AnyElement, App, Bounds, Global, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, StatefulInteractiveElement, Styled,
    canvas, component::tooltip::Tooltip, div, px, relative,
};

use super::{
    cdp::{self, Cdp, pb},
    target,
};
use crate::{
    base::{icons, storage},
    platform::commands::{self, Command},
    theme,
    workbench::parts,
};

const CAPABILITY: &str = "media.audio";
const MUTE: &str = "console.toggleSound";
const VOLUME_KEY: &str = "console.soundVolume";
const MUTED_KEY: &str = "console.soundMuted";

/// How often the output is asked for again while there is none, and the stream after it broke.
const AGAIN: Duration = Duration::from_secs(1);
/// An output that played nothing of what it has for this long is gone.
const STUCK: Duration = Duration::from_secs(1);

// ── What waits to be played ──────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Format {
    rate: u32,
    channels: u16,
}

impl Format {
    fn of(chunk: &pb::AudioChunk) -> Option<Self> {
        let channels = u16::try_from(chunk.channels).ok()?;
        ((4_000..=192_000).contains(&chunk.sample_rate) && (1..=2).contains(&channels)).then_some(
            Self {
                rate: chunk.sample_rate,
                channels,
            },
        )
    }

    /// Samples in this many milliseconds, whole for every channel.
    fn samples(self, ms: u32) -> usize {
        (self.rate * ms / 1000) as usize * usize::from(self.channels)
    }
}

/// What the output takes at once.
const BLOCK_MS: u32 = 10;
/// Waiting before it starts, so that an uneven stream does not stutter.
const START_MS: u32 = 40;
/// Waiting at most: past it the oldest is dropped, down to what it starts with.
const MOST_MS: u32 = 120;

#[derive(Default)]
struct Queue {
    format: Option<Format>,
    samples: VecDeque<i16>,
    flowing: bool,
}

impl Queue {
    fn push(&mut self, format: Format, pcm: &[u8]) {
        if self.format != Some(format) {
            self.clear();
            self.format = Some(format);
        }
        let (samples, _) = pcm.as_chunks::<2>();
        let whole = samples.len() - samples.len() % usize::from(format.channels);
        self.samples
            .extend(samples[..whole].iter().map(|s| i16::from_le_bytes(*s)));
        // An emulator may send more than that at a time.
        if self.samples.len() > format.samples(MOST_MS) + 2 * whole {
            let keep = format.samples(START_MS) + whole;
            self.samples.drain(..self.samples.len() - keep);
        }
    }

    /// The next block; None until there is enough to start (again).
    fn take(&mut self) -> Option<Vec<i16>> {
        let format = self.format?;
        let block = format.samples(BLOCK_MS);
        let needed = if self.flowing {
            block
        } else {
            format.samples(START_MS)
        };
        self.flowing = self.samples.len() >= needed;
        self.flowing.then(|| self.samples.drain(..block).collect())
    }

    fn clear(&mut self) {
        self.samples.clear();
        self.flowing = false;
    }
}

/// A slider's volume as loudness is heard: half way is a quarter of the amplitude.
fn scale(samples: &mut [i16], volume: f32) {
    let gain = volume.clamp(0., 1.).powi(2);
    if gain < 1. {
        for s in samples {
            *s = (f32::from(*s) * gain) as i16;
        }
    }
}

// ── The thread that plays it ─────────────────────────────────────────────────

/// Where sound goes: Windows' output, or a test's.
trait Output {
    /// Whether it takes another block now; an error when it is gone.
    fn has_room(&mut self) -> Result<bool, String>;
    fn write(&mut self, block: &[i16]) -> Result<(), String>;
    /// Drops what it has not played.
    fn silence(&mut self);
}

type Opened = Result<Box<dyn Output>, String>;

#[derive(Default)]
struct Playing {
    queue: Queue,
    volume: f32,
    paused: bool,
    /// A pause began: what the output still has goes too.
    silence: bool,
    /// Why nothing is heard.
    problem: Option<String>,
}

#[derive(Default)]
struct Shared {
    playing: Mutex<Playing>,
    changed: Condvar,
    over: AtomicBool,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Playing> {
        self.playing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn push(&self, chunk: &pb::AudioChunk) {
        let Some(format) = Format::of(chunk) else {
            self.lock().problem = Some(format!(
                "The emulator's sound is {} Hz with {} channels, which Studio does not play.",
                chunk.sample_rate, chunk.channels
            ));
            return;
        };
        let mut playing = self.lock();
        // What was on its way when the pause came.
        if !playing.paused {
            playing.queue.push(format, &chunk.pcm);
            drop(playing);
            self.changed.notify_one();
        }
    }

    fn set_paused(&self, paused: bool) {
        let mut playing = self.lock();
        if playing.paused != paused {
            playing.paused = paused;
            playing.silence |= paused;
            playing.queue.clear();
            drop(playing);
            self.changed.notify_one();
        }
    }

    fn wait(&self, playing: MutexGuard<'_, Playing>, most: Duration) {
        drop(self.changed.wait_timeout(playing, most));
    }
}

/// Plays what is pushed until it is over.
fn play(shared: &Shared, open: &mut dyn FnMut(Format) -> Opened) {
    let mut output: Option<(Format, Box<dyn Output>)> = None;
    let mut open_after = Instant::now();
    while !shared.over.load(Ordering::SeqCst) {
        let mut playing = shared.lock();
        if std::mem::take(&mut playing.silence) {
            drop(playing);
            if let Some((_, o)) = &mut output {
                o.silence();
            }
            continue;
        }
        let Some(format) = playing.queue.format.filter(|_| !playing.paused) else {
            shared.wait(playing, Duration::from_millis(500));
            continue;
        };
        let Some((_, o)) = output.as_mut().filter(|(f, _)| *f == format) else {
            if Instant::now() < open_after {
                // What nobody hears is not kept for later.
                playing.queue.clear();
                shared.wait(playing, Duration::from_millis(50));
                continue;
            }
            drop(playing);
            // The old one first: some outputs open only once.
            output = None;
            let opened = open(format);
            shared.lock().problem = opened.as_ref().err().cloned();
            match opened {
                Ok(o) => output = Some((format, o)),
                Err(_) => open_after = Instant::now() + AGAIN,
            }
            continue;
        };
        drop(playing);
        let written = o.has_room().and_then(|room| {
            if !room {
                std::thread::sleep(Duration::from_millis(3));
                return Ok(());
            }
            let mut playing = shared.lock();
            // A pause may have come since: it is seen to first.
            if playing.silence {
                return Ok(());
            }
            let volume = playing.volume;
            match playing.queue.take() {
                Some(mut block) => {
                    drop(playing);
                    scale(&mut block, volume);
                    o.write(&block)
                }
                None => {
                    shared.wait(playing, Duration::from_millis(50));
                    Ok(())
                }
            }
        });
        if let Err(e) = written {
            output = None;
            shared.lock().problem = Some(e);
            open_after = Instant::now();
        }
    }
}

// ── Windows' output ──────────────────────────────────────────────────────────

/// `waveOut*`: the oldest of Windows' sound interfaces and the smallest. Its "wave mapper" is the default output,
/// follows when the user picks another, and takes any sample rate (the DS's is 32,728 Hz).
#[cfg(windows)]
mod device {
    use super::*;

    #[repr(C, packed)]
    struct WaveFormat {
        tag: u16,
        channels: u16,
        rate: u32,
        bytes_per_second: u32,
        block_align: u16,
        bits: u16,
        extra: u16,
    }

    #[repr(C)]
    struct WaveHeader {
        data: *mut i16,
        length: u32,
        recorded: u32,
        user: usize,
        flags: u32,
        loops: u32,
        next: *mut WaveHeader,
        reserved: usize,
    }

    #[link(name = "winmm")]
    unsafe extern "system" {
        fn waveOutOpen(
            handle: *mut isize,
            device: u32,
            format: *const WaveFormat,
            callback: usize,
            instance: usize,
            flags: u32,
        ) -> u32;
        fn waveOutPrepareHeader(handle: isize, header: *mut WaveHeader, size: u32) -> u32;
        fn waveOutUnprepareHeader(handle: isize, header: *mut WaveHeader, size: u32) -> u32;
        fn waveOutWrite(handle: isize, header: *mut WaveHeader, size: u32) -> u32;
        fn waveOutReset(handle: isize) -> u32;
        fn waveOutClose(handle: isize) -> u32;
        fn waveOutGetErrorTextW(error: u32, text: *mut u16, length: u32) -> u32;
    }

    const WAVE_MAPPER: u32 = u32::MAX;
    const PCM: u16 = 1;
    const IN_QUEUE: u32 = 0x10;
    const BAD_DEVICE: u32 = 2;
    const NO_DRIVER: u32 = 6;
    const HEADER: u32 = std::mem::size_of::<WaveHeader>() as u32;
    /// 50 ms with the output.
    const BLOCKS: usize = 5;

    fn describe(error: u32) -> String {
        if matches!(error, BAD_DEVICE | NO_DRIVER) {
            return "Windows has no sound output now.".into();
        }
        let mut text = [0u16; 256];
        // SAFETY: the buffer is as long as said.
        unsafe { waveOutGetErrorTextW(error, text.as_mut_ptr(), text.len() as u32) };
        let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
        format!(
            "The sound output failed: {}",
            String::from_utf16_lossy(&text[..end])
        )
    }

    /// A header and its samples, which the output reads until it is done with them; both stay where they are.
    struct Block {
        header: *mut WaveHeader,
        samples: *mut [i16],
    }

    impl Block {
        fn is_queued(&self) -> bool {
            // SAFETY: made by Box::into_raw and freed only in `free`; the output's own thread changes the flags.
            unsafe { (&raw const (*self.header).flags).read_volatile() & IN_QUEUE != 0 }
        }

        /// SAFETY: the output must be done with it.
        unsafe fn free(self) {
            unsafe {
                drop(Box::from_raw(self.header));
                drop(Box::from_raw(self.samples));
            }
        }
    }

    pub struct WaveOut {
        handle: isize,
        blocks: Vec<Block>,
        /// The blocks it had, and since when it has had as many.
        queued: (usize, Instant),
    }

    pub fn open(format: Format) -> Opened {
        let align = format.channels * 2;
        let wave = WaveFormat {
            tag: PCM,
            channels: format.channels,
            rate: format.rate,
            bytes_per_second: format.rate * u32::from(align),
            block_align: align,
            bits: 16,
            extra: 0,
        };
        let mut handle = 0;
        // SAFETY: the format is read during the call only; no callback is asked for.
        let error = unsafe { waveOutOpen(&mut handle, WAVE_MAPPER, &wave, 0, 0, 0) };
        if error != 0 {
            return Err(describe(error));
        }
        let mut out = WaveOut {
            handle,
            blocks: Vec::new(),
            queued: (0, Instant::now()),
        };
        for _ in 0..BLOCKS {
            let samples = Box::into_raw(vec![0i16; format.samples(BLOCK_MS)].into_boxed_slice());
            let header = Box::into_raw(Box::new(WaveHeader {
                data: samples.cast(),
                length: (samples.len() * 2) as u32,
                recorded: 0,
                user: 0,
                flags: 0,
                loops: 0,
                next: std::ptr::null_mut(),
                reserved: 0,
            }));
            out.blocks.push(Block { header, samples });
            // SAFETY: the header and its samples live until the output is closed (Drop).
            let error = unsafe { waveOutPrepareHeader(handle, header, HEADER) };
            if error != 0 {
                return Err(describe(error));
            }
        }
        Ok(Box::new(out))
    }

    impl Output for WaveOut {
        fn has_room(&mut self) -> Result<bool, String> {
            let queued = self.blocks.iter().filter(|b| b.is_queued()).count();
            if queued != self.queued.0 {
                self.queued = (queued, Instant::now());
            }
            if queued == self.blocks.len() && self.queued.1.elapsed() > STUCK {
                return Err("The sound output stopped.".into());
            }
            Ok(queued < self.blocks.len())
        }

        fn write(&mut self, block: &[i16]) -> Result<(), String> {
            let Some(free) = self.blocks.iter().find(|b| !b.is_queued()) else {
                return Ok(());
            };
            // SAFETY: the output is done with this block, so nothing else reads or writes its samples; a block is
            // as long as those made in `open`, and a shorter one is said to be.
            let error = unsafe {
                let samples = &mut *free.samples;
                let n = block.len().min(samples.len());
                samples[..n].copy_from_slice(&block[..n]);
                (*free.header).length = (n * 2) as u32;
                waveOutWrite(self.handle, free.header, HEADER)
            };
            // Counted from here: it was empty for as long as nothing came.
            self.queued = (self.queued.0 + 1, Instant::now());
            if error == 0 {
                Ok(())
            } else {
                Err(describe(error))
            }
        }

        fn silence(&mut self) {
            // SAFETY: the handle is open until Drop.
            unsafe { waveOutReset(self.handle) };
        }
    }

    impl Drop for WaveOut {
        fn drop(&mut self) {
            // SAFETY: a reset gives every block back; one the output would not let go of (a device pulled out while
            // it read it) is left in memory, never freed under it.
            unsafe {
                waveOutReset(self.handle);
                for block in self.blocks.drain(..) {
                    if waveOutUnprepareHeader(self.handle, block.header, HEADER) == 0
                        && !block.is_queued()
                    {
                        block.free();
                    }
                }
                waveOutClose(self.handle);
            }
        }
    }
}

#[cfg(not(windows))]
mod device {
    use super::*;

    pub fn open(_: Format) -> Opened {
        Err("Game sound is played on Windows only.".into())
    }
}

// ── Following the emulator ───────────────────────────────────────────────────

struct Player {
    /// The connection it plays (`target::generation`).
    of: u64,
    shared: Arc<Shared>,
    stream: AbortHandle,
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stream.abort();
        self.shared.over.store(true, Ordering::SeqCst);
        self.shared.changed.notify_one();
    }
}

impl Player {
    fn start(
        of: u64,
        cdp: Cdp,
        volume: f32,
        mut open: impl FnMut(Format) -> Opened + Send + 'static,
    ) -> Self {
        let shared = Arc::new(Shared::default());
        shared.lock().volume = volume;
        let (stream, handle) = abortable(listen(cdp, shared.clone()));
        cdp::spawn(async move {
            let _ = stream.await;
        });
        let playing = shared.clone();
        // The output is made, used and closed on this thread.
        let thread = std::thread::Builder::new().name("game-sound".into());
        if let Err(e) = thread.spawn(move || play(&playing, &mut open)) {
            shared.lock().problem = Some(e.to_string());
        }
        Self {
            of,
            shared,
            stream: handle,
        }
    }
}

/// Takes the emulator's sound for as long as it is wanted.
async fn listen(cdp: Cdp, shared: Arc<Shared>) {
    loop {
        let ended = match cdp.media_client().audio(pb::AudioRequest {}).await {
            Ok(reply) => {
                let mut stream = reply.into_inner();
                shared.lock().problem = None;
                loop {
                    match stream.message().await {
                        Ok(Some(chunk)) => shared.push(&chunk),
                        Ok(None) => break None,
                        Err(e) => break Some(e),
                    }
                }
            }
            Err(e) => Some(e),
        };
        if let Some(e) = ended {
            shared.lock().problem = Some(format!("No sound: {}", cdp::describe(&e)));
            if e.code() == tonic::Code::Unimplemented {
                return;
            }
        }
        tokio::time::sleep(AGAIN).await;
    }
}

struct Sound {
    /// 0 to 1.
    volume: f32,
    muted: bool,
    player: Option<Player>,
    /// What it is played through (the tests' is not the computer's).
    open: fn(Format) -> Opened,
    /// The volume's track as last drawn, and whether it is being dragged.
    track: Bounds<Pixels>,
    dragging: bool,
}

impl Default for Sound {
    fn default() -> Self {
        Self {
            volume: storage::get_f32(VOLUME_KEY, 1.).clamp(0., 1.),
            muted: storage::get_bool(MUTED_KEY, true),
            player: None,
            open: device::open,
            track: Bounds::default(),
            dragging: false,
        }
    }
}

impl Global for Sound {}

pub fn register(cx: &mut App) {
    commands::register(
        cx,
        Command::new(MUTE, "Mute or Unmute the Game", |_, cx| {
            let muted = !cx.default_global::<Sound>().muted;
            set_muted(muted, cx);
        })
        .category("Run")
        .enabled(|cx| target::has_capability(cx, CAPABILITY)),
    );
    cx.observe_global::<target::Console>(follow).detach();
}

/// Starts, pauses or stops the sound as the emulator does.
fn follow(cx: &mut App) {
    let wanted = target::is_connected(cx) && target::has_capability(cx, CAPABILITY);
    let (of, paused) = (target::generation(cx), target::is_paused(cx));
    let connection = target::connection(cx).filter(|_| wanted);
    let sound = cx.default_global::<Sound>();
    let Some(cdp) = connection.filter(|_| !sound.muted) else {
        sound.player = None;
        return;
    };
    if sound.player.as_ref().is_none_or(|p| p.of != of) {
        sound.player = Some(Player::start(of, cdp, sound.volume, sound.open));
    }
    if let Some(p) = &sound.player {
        p.shared.set_paused(paused);
    }
}

fn set_muted(muted: bool, cx: &mut App) {
    cx.default_global::<Sound>().muted = muted;
    storage::set(MUTED_KEY, muted);
    follow(cx);
    cx.refresh_windows();
}

/// Sets the volume; turning it up is also how to hear a muted game again.
fn set_volume(volume: f32, cx: &mut App) {
    let volume = volume.clamp(0., 1.);
    let sound = cx.default_global::<Sound>();
    sound.volume = volume;
    if let Some(p) = &sound.player {
        p.shared.lock().volume = volume;
    }
    let unmute = sound.muted && volume > 0.;
    storage::set_soon(cx, VOLUME_KEY, volume);
    if unmute {
        set_muted(false, cx);
    }
    cx.refresh_windows();
}

/// The volume where the mouse is on the track.
fn volume_at(x: Pixels, track: Bounds<Pixels>) -> f32 {
    ((x - track.origin.x) / track.size.width.max(px(1.))).clamp(0., 1.)
}

/// The mute button and the volume for the Game view's bar; None while the emulator streams no sound.
pub fn controls(cx: &mut App) -> Option<AnyElement> {
    if !target::is_connected(cx) || !target::has_capability(cx, CAPABILITY) {
        return None;
    }
    let sound = cx.default_global::<Sound>();
    let silent = sound.muted || sound.volume == 0.;
    let volume = if sound.muted { 0. } else { sound.volume };
    let problem = sound
        .player
        .as_ref()
        .and_then(|p| p.shared.lock().problem.clone());
    let failed = problem.is_some();
    let title = problem.unwrap_or_else(|| {
        if sound.muted {
            "Unmute the Game".into()
        } else {
            "Mute the Game".into()
        }
    });
    let mute = parts::action_button(
        "game-mute",
        if silent || failed {
            icons::MUTE
        } else {
            icons::UNMUTE
        },
    )
    .tooltip(parts::command_tooltip(title, MUTE))
    .on_click(|_, window, cx| commands::execute(MUTE, window, cx));
    let track = div()
        .id("game-volume")
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .w(px(64.))
        .h(px(22.))
        .cursor_pointer()
        .tooltip(move |window, cx| {
            Tooltip::new(format!("Volume {:.0}%", volume * 100.)).build(window, cx)
        })
        .on_mouse_down(MouseButton::Left, |e: &MouseDownEvent, _, cx| {
            let sound = cx.default_global::<Sound>();
            sound.dragging = true;
            let volume = volume_at(e.position.x, sound.track);
            set_volume(volume, cx);
        })
        .child(
            // Where it is; and the drag, which goes on when the mouse leaves the track.
            canvas(
                |bounds, _, cx| cx.default_global::<Sound>().track = bounds,
                |_, _, window, cx| {
                    if !cx.default_global::<Sound>().dragging {
                        return;
                    }
                    window.on_mouse_event(|e: &MouseMoveEvent, _, _, cx| {
                        let sound = cx.default_global::<Sound>();
                        if !sound.dragging {
                            return;
                        }
                        if e.pressed_button != Some(MouseButton::Left) {
                            sound.dragging = false;
                            return;
                        }
                        let volume = volume_at(e.position.x, sound.track);
                        set_volume(volume, cx);
                    });
                    window.on_mouse_event(|_: &MouseUpEvent, _, _, cx| {
                        cx.default_global::<Sound>().dragging = false;
                    });
                },
            )
            .absolute()
            .size_full(),
        )
        .child(
            div()
                .w_full()
                .h(px(4.))
                .rounded_full()
                .bg(theme::input_border())
                .child(
                    div()
                        .h_full()
                        .w(relative(volume))
                        .rounded_full()
                        .bg(theme::focus_border()),
                ),
        );
    Some(
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(mute)
            .child(track)
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const DS: Format = Format {
        rate: 32_728,
        channels: 2,
    };

    /// `ms` of sound, every sample `value`.
    fn pcm(format: Format, ms: u32, value: i16) -> Vec<u8> {
        value.to_le_bytes().repeat(format.samples(ms))
    }

    #[test]
    fn sound_starts_with_a_little_waiting_and_starts_again_after_a_gap() {
        let mut q = Queue::default();
        assert_eq!(q.take(), None);
        q.push(DS, &pcm(DS, 30, 1));
        assert_eq!(q.take(), None, "not enough to start");
        q.push(DS, &pcm(DS, 20, 1));
        let block = q.take().unwrap();
        assert_eq!(block.len(), DS.samples(BLOCK_MS));
        while q.take().is_some() {}
        q.push(DS, &pcm(DS, 20, 1));
        assert_eq!(q.take(), None, "it ran dry: it waits again");
    }

    #[test]
    fn sound_never_falls_far_behind() {
        let mut q = Queue::default();
        // An emulator at twice its speed: 20 ms come for each 10 ms played.
        let mut longest = 0;
        for i in 0..1000 {
            q.push(DS, &pcm(DS, 20, i));
            q.take();
            longest = longest.max(q.samples.len());
        }
        assert!(longest <= DS.samples(MOST_MS + 40), "{longest}");
        // What is left is the newest.
        assert_eq!(q.samples.back(), Some(&999));
        assert!(q.samples.iter().all(|s| *s > 990));
        // Chunks longer than all that still play whole.
        let mut q = Queue::default();
        for _ in 0..3 {
            q.push(DS, &pcm(DS, 200, 7));
            for _ in 0..19 {
                assert!(q.take().is_some());
            }
        }
    }

    #[test]
    fn another_format_starts_afresh() {
        let mut q = Queue::default();
        q.push(DS, &pcm(DS, 100, 1));
        let mono = Format {
            rate: 48_000,
            channels: 1,
        };
        q.push(mono, &pcm(mono, 50, 2));
        assert_eq!(q.take().unwrap(), vec![2; 480]);
        // Half a sample at the end is left out.
        q.push(mono, &[0; 3]);
        let chunk = |sample_rate, channels| pb::AudioChunk {
            sample_rate,
            channels,
            ..Default::default()
        };
        assert_eq!(Format::of(&chunk(32_728, 2)), Some(DS));
        assert_eq!(Format::of(&chunk(0, 2)), None);
        assert_eq!(Format::of(&chunk(48_000, 6)), None);
    }

    #[test]
    fn the_volume_scales() {
        let mut s = [1000, -1000, i16::MIN];
        scale(&mut s, 1.);
        assert_eq!(s, [1000, -1000, i16::MIN]);
        scale(&mut s, 0.5);
        assert_eq!(s, [250, -250, i16::MIN / 4]);
        scale(&mut s, 0.);
        assert_eq!(s, [0; 3]);
    }

    /// An output that keeps what it is given, and breaks after `lasts` blocks.
    struct Fake {
        heard: Arc<Mutex<Vec<i16>>>,
        silenced: Arc<AtomicBool>,
        lasts: usize,
    }

    impl Output for Fake {
        fn has_room(&mut self) -> Result<bool, String> {
            Ok(true)
        }

        fn write(&mut self, block: &[i16]) -> Result<(), String> {
            if self.lasts == 0 {
                return Err("pulled out".into());
            }
            self.lasts -= 1;
            self.heard.lock().unwrap().push(block[0]);
            Ok(())
        }

        fn silence(&mut self) {
            self.silenced.store(true, Ordering::SeqCst);
        }
    }

    fn until(what: &str, f: impl Fn() -> bool) {
        let start = Instant::now();
        while !f() {
            assert!(start.elapsed() < Duration::from_secs(10), "{what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn plays_through_a_lost_output_and_is_silent_when_paused() {
        let shared = Arc::new(Shared::default());
        shared.lock().volume = 1.;
        let heard = Arc::new(Mutex::new(Vec::new()));
        let silenced = Arc::new(AtomicBool::new(false));
        let opened = Arc::new(Mutex::new(0));
        let (s, h, q, n) = (
            shared.clone(),
            heard.clone(),
            silenced.clone(),
            opened.clone(),
        );
        let thread = std::thread::spawn(move || {
            play(&s, &mut |format| {
                assert_eq!(format, DS);
                let mut n = n.lock().unwrap();
                *n += 1;
                // Works, then is pulled out; there is none at first; then there is one again.
                match *n {
                    1 => Ok(Box::new(Fake {
                        heard: h.clone(),
                        silenced: q.clone(),
                        lasts: 3,
                    }) as Box<dyn Output>),
                    2 => Err("none".into()),
                    _ => Ok(Box::new(Fake {
                        heard: h.clone(),
                        silenced: q.clone(),
                        lasts: usize::MAX,
                    })),
                }
            })
        });
        let chunk = |value| pb::AudioChunk {
            sample_rate: DS.rate,
            channels: 2,
            pcm: pcm(DS, 60, value),
            frame: 0,
        };
        shared.push(&chunk(1));
        until("the first output", || heard.lock().unwrap().len() == 3);
        until("the problem is said", || {
            shared.lock().problem.as_deref() == Some("none")
        });
        until("another output", || {
            shared.push(&chunk(2));
            heard.lock().unwrap().last() == Some(&2)
        });
        assert_eq!(*opened.lock().unwrap(), 3);
        assert_eq!(shared.lock().problem, None);

        shared.set_paused(true);
        until("the output is silenced", || silenced.load(Ordering::SeqCst));
        let before = heard.lock().unwrap().len();
        shared.push(&chunk(3));
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(heard.lock().unwrap().len(), before);
        shared.set_paused(false);
        shared.push(&chunk(4));
        until("it goes on", || heard.lock().unwrap().last() == Some(&4));
        assert!(!heard.lock().unwrap().contains(&3));

        shared.over.store(true, Ordering::SeqCst);
        shared.changed.notify_one();
        thread.join().unwrap();
    }

    static HEARD: Mutex<Vec<i16>> = Mutex::new(Vec::new());

    #[gpui_kit::test]
    fn the_connected_emulators_sound_is_played(cx: &mut gpui_kit::TestAppContext) {
        let server = super::super::fake::Server::start();
        cx.update(|cx| {
            register(cx);
            cx.default_global::<Sound>().open = |_| Ok(Box::new(Noted));
        });
        server.attach(cx);
        // Muted until someone asks for sound.
        cx.run_until_parked();
        cx.update(|cx| {
            let sound = cx.global::<Sound>();
            assert!(sound.muted && sound.player.is_none());
        });
        assert_eq!(server.listeners(), 0);
        cx.update(|cx| set_muted(false, cx));
        let heard = |v: i16| HEARD.lock().unwrap().contains(&v);
        server.wait(cx, "sound", |_| {
            server.play(100);
            heard(100)
        });
        // Half the volume, kept.
        cx.update(|cx| set_volume(0.5, cx));
        server.wait(cx, "quieter sound", |_| {
            server.play(100);
            heard(25)
        });
        // A pause in the emulator is one here.
        cx.update(target::pause);
        server.wait(cx, "the pause", |cx| {
            let s = cx.global::<Sound>();
            s.player.as_ref().is_some_and(|p| p.shared.lock().paused)
        });
        // Muted, the emulator is not even asked for it.
        cx.update(|cx| set_muted(true, cx));
        server.wait(cx, "the stream's end", |_| {
            server.play(100);
            server.listeners() == 0
        });
        cx.update(|cx| set_muted(false, cx));
        server.wait(cx, "the stream again", |_| server.listeners() == 1);
        cx.update(target::stop);
        server.wait(cx, "the end with the connection", |cx| {
            server.play(100);
            cx.global::<Sound>().player.is_none() && server.listeners() == 0
        });
        assert_eq!(storage::get_f32(VOLUME_KEY, 1.), 0.5);
    }

    /// Notes what is played where the test sees it.
    struct Noted;

    impl Output for Noted {
        fn has_room(&mut self) -> Result<bool, String> {
            Ok(true)
        }

        fn write(&mut self, block: &[i16]) -> Result<(), String> {
            HEARD.lock().unwrap().push(block[0]);
            Ok(())
        }

        fn silence(&mut self) {}
    }
}
