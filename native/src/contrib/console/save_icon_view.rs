//! The save icons of the Memory Card and HDD browsers: small still ones for the lists, and the stage beside them, on
//! which the selected save's icon turns and moves. They are drawn on a background thread (save_icon.rs).

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use gpui_kit::{
    App, Context, IntoElement, ObjectFit, ParentElement, Render, RenderImage, Styled, StyledImage,
    Window, div, img, prelude::FluentBuilder, px, rgb,
};

use super::save_icon::{self, IconSys, Model};
use crate::{
    base::icons::{Glyph, icon},
    theme,
    workbench::page,
};

/// A list's pictures are this large on the screen, and twice that in pixels for screens that scale.
pub const SMALL: f32 = 48.;
/// The stage's picture, in pixels.
const LARGE: usize = 480;
const FRAME: Duration = Duration::from_millis(33);
/// Not drawn for this long, the stage is not on the screen: it stops until it is drawn again.
const HIDDEN: Duration = Duration::from_millis(500);

/// A save's icon.sys and the models it names (each may be missing).
#[derive(Clone, Default)]
pub struct SaveIcons {
    pub sys: Option<Arc<IconSys>>,
    /// In the list, while copying, while deleting. The same file is the same model.
    pub models: [Option<Arc<Model>>; 3],
    pub small: Option<Arc<RenderImage>>,
    /// Why there is no icon, when there is none.
    pub problem: Option<String>,
}

/// Reads the models `sys` names with `read`, and draws the small picture. Slow: not for the UI thread.
pub fn icons_of(
    sys: Result<IconSys, String>,
    mut read: impl FnMut(&str) -> Option<Vec<u8>>,
) -> SaveIcons {
    let sys = match sys {
        Ok(sys) => sys,
        Err(problem) => {
            return SaveIcons {
                problem: Some(problem),
                ..SaveIcons::default()
            };
        }
    };
    let mut models: [Option<Arc<Model>>; 3] = Default::default();
    for i in 0..3 {
        let name = &sys.models[i];
        models[i] = match (0..i).find(|o| sys.models[*o].eq_ignore_ascii_case(name)) {
            Some(same) => models[same].clone(),
            None if name.is_empty() => None,
            None => read(name)
                .and_then(|b| save_icon::parse_model(&b).ok())
                .map(Arc::new),
        };
    }
    let small = models[0].as_ref().and_then(|m| {
        let size = SMALL as usize * 2;
        picture(save_icon::render_smooth(m, Some(&sys), size, 0.), size)
    });
    SaveIcons {
        problem: models[0].is_none().then(|| {
            format!(
                "{} is not in the save, or does not read.",
                match sys.models[0].as_str() {
                    "" => "Its icon",
                    name => name,
                }
            )
        }),
        sys: Some(Arc::new(sys)),
        models,
        small,
    }
}

impl SaveIcons {
    /// The models that are not the same as an earlier one, by their place.
    pub fn variants(&self) -> Vec<usize> {
        (0..3)
            .filter(|i| {
                let Some(own) = &self.models[*i] else {
                    return false;
                };
                !self.models[..*i]
                    .iter()
                    .flatten()
                    .any(|m| Arc::ptr_eq(m, own))
            })
            .collect()
    }

    /// Lets the graphics card forget the small picture.
    pub fn release(&mut self, cx: &mut App) {
        if let Some(image) = self.small.take() {
            cx.drop_image(image, None);
        }
    }
}

fn picture(bgra: Vec<u8>, size: usize) -> Option<Arc<RenderImage>> {
    let buffer = image::RgbaImage::from_raw(size as u32, size as u32, bgra)?;
    Some(Arc::new(RenderImage::new(smallvec::smallvec![
        image::Frame::new(buffer)
    ])))
}

/// The small picture for a list, or `fallback` where there is none.
pub fn small(icons: Option<&SaveIcons>, fallback: Glyph) -> impl IntoElement {
    div()
        .size(px(SMALL))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .map(|d| match icons.and_then(|i| i.small.clone()) {
            Some(image) => d.child(img(image).size(px(SMALL))),
            None => d.child(icon(fallback, px(22.)).text_color(theme::description_foreground())),
        })
}

/// What the stage shows.
#[derive(Clone, Default)]
struct Shown {
    model: Option<Arc<Model>>,
    sys: Option<Arc<IconSys>>,
}

/// The large picture. It fills what it is put in.
pub struct Stage {
    shown: Shown,
    note: Option<String>,
    fallback: Glyph,
    image: Option<Arc<RenderImage>>,
    started: Instant,
    drawn: Instant,
    running: bool,
    /// Counts what was shown, so that a picture of the last one is dropped.
    turn: usize,
}

impl Stage {
    pub fn new(fallback: Glyph, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| {
            if let Some(image) = this.image.take() {
                cx.drop_image(image, None);
            }
        })
        .detach();
        Self {
            shown: Shown::default(),
            note: None,
            fallback,
            image: None,
            started: Instant::now(),
            drawn: Instant::now(),
            running: false,
            turn: 0,
        }
    }

    /// Shows a save's icon: the one in place `which`, or the first where that is missing.
    pub fn show(&mut self, icons: Option<&SaveIcons>, which: usize, cx: &mut Context<Self>) {
        let empty = SaveIcons::default();
        let icons = icons.unwrap_or(&empty);
        self.note = icons.problem.clone();
        self.shown = Shown {
            model: icons.models[which]
                .clone()
                .or_else(|| icons.models[0].clone()),
            sys: icons.sys.clone(),
        };
        self.turn += 1;
        if self.shown.sys.is_none()
            && let Some(old) = self.image.take()
        {
            cx.drop_image(old, None);
        }
        cx.notify();
    }

    /// Draws one picture after the other while the stage is on the screen.
    fn run(&mut self, cx: &mut Context<Self>) {
        self.running = true;
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(Some((shown, seconds, turn))) = this.update(cx, |this, _| {
                    let go = this.shown.sys.is_some() && this.drawn.elapsed() < HIDDEN;
                    this.running = go;
                    go.then(|| {
                        (
                            this.shown.clone(),
                            this.started.elapsed().as_secs_f32(),
                            this.turn,
                        )
                    })
                }) else {
                    return;
                };
                let still = shown.model.is_none();
                let image = cx
                    .background_executor()
                    .spawn(async move {
                        let (model, sys) = (shown.model.as_deref(), shown.sys.as_deref());
                        picture(save_icon::render(model, sys, true, LARGE, seconds), LARGE)
                    })
                    .await;
                let going = this.update(cx, |this, cx| {
                    if this.turn == turn
                        && let Some(image) = image
                    {
                        if let Some(old) = this.image.replace(image) {
                            cx.drop_image(old, None);
                        }
                        cx.notify();
                        // Colours alone do not move.
                        if still {
                            this.shown.sys = None;
                        }
                    }
                });
                if going.is_err() {
                    return;
                }
                cx.background_executor().timer(FRAME).await;
            }
        })
        .detach();
    }
}

impl Render for Stage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drawn = Instant::now();
        if !self.running && self.shown.sys.is_some() {
            self.run(cx);
        }
        div()
            .size_full()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .overflow_hidden()
            .bg(rgb(0x1b1b1f))
            .map(|d| match self.image.clone() {
                Some(image) => d.child(img(image).size_full().object_fit(ObjectFit::Contain)),
                None => d.child(
                    icon(self.fallback, px(56.)).text_color(theme::description_foreground()),
                ),
            })
            .when_some(self.note.clone(), |d, note| {
                d.child(
                    page::muted(note)
                        .absolute()
                        .left(px(8.))
                        .right(px(8.))
                        .bottom(px(8.))
                        .text_center()
                        .text_size(px(12.)),
                )
            })
    }
}
