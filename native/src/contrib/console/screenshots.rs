//! Save Screenshot: the console's screen as a PNG, at the size the console draws it (not the size of the Game view),
//! in `console.screenshotFolder`, else in the Pictures folder.

use std::{
    io::Write,
    path::{Path, PathBuf},
};

use gpui_kit::{App, AsyncApp};
use serde_json::json;

use super::{cdp, run_info, snapshots, target};
use crate::{
    platform::{
        commands::{self, Command},
        configuration::{self, Browse, Kind, Section, Setting},
        menus::{self, MenuEntry},
        notifications,
    },
    workbench::parts,
};

pub const SAVE: &str = "console.saveScreenshot";
const FOLDER: &str = "console.screenshotFolder";

/// The user's Pictures folder, which may have been moved (to OneDrive, another drive).
#[cfg(windows)]
fn pictures() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);
    /// `FOLDERID_Pictures`.
    const PICTURES: Guid = Guid(
        0x33E2_8130,
        0x4E1E,
        0x4676,
        [0x83, 0x5A, 0x98, 0x39, 0x5C, 0x3B, 0xC3, 0xBB],
    );
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHGetKnownFolderPath(
            id: *const Guid,
            flags: u32,
            token: isize,
            path: *mut *mut u16,
        ) -> i32;
    }
    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoTaskMemFree(p: *mut u16);
    }
    let mut text = std::ptr::null_mut();
    // Windows gives a string it allocated, ended by a zero, which is freed here whether or not it succeeded.
    unsafe {
        let found = SHGetKnownFolderPath(&PICTURES, 0, 0, &mut text) == 0 && !text.is_null();
        let path = found.then(|| {
            let length = (0..).take_while(|i| *text.add(*i) != 0).count();
            PathBuf::from(std::ffi::OsString::from_wide(std::slice::from_raw_parts(
                text, length,
            )))
        });
        CoTaskMemFree(text);
        path
    }
}

#[cfg(not(windows))]
fn pictures() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join("Pictures"))
}

fn folder(cx: &App) -> Option<PathBuf> {
    let set = configuration::get_string(cx, FOLDER);
    match set.trim() {
        "" => pictures().map(|p| p.join("Code Designer Studio")),
        set => Some(PathBuf::from(set)),
    }
}

/// Writes `png` under the game's name and the time, beside a screenshot of the same second.
fn write(folder: &Path, game: &str, taken: u64, png: &[u8]) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    let game: String = game
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .take(80)
        .collect();
    let name = format!(
        "{} {}",
        game.trim(),
        snapshots::local_stamp(taken).replace(':', "-")
    );
    let mut n = 1;
    loop {
        let path = folder.join(match n {
            1 => format!("{name}.png"),
            _ => format!("{name} ({n}).png"),
        });
        match std::fs::File::create_new(&path) {
            Ok(mut file) => {
                return match file.write_all(png) {
                    Ok(()) => Ok(path),
                    Err(e) => {
                        drop(file);
                        let _ = std::fs::remove_file(&path);
                        Err(e)
                    }
                };
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    }
}

fn save(cx: &mut App) {
    let (Some(connection), Some(folder)) = (target::connection(cx), folder(cx)) else {
        return;
    };
    let game = run_info::loaded_game(cx)
        .map(|g| g.title)
        .or_else(|| Some(target::description(cx)?.system.as_ref()?.name.clone()))
        .unwrap_or_else(|| "Screenshot".into());
    let taken = snapshots::now_ms();
    let task = cdp::run(async move {
        let (png, _) = snapshots::screenshot_png(&connection)
            .await
            .ok_or_else(|| "the emulator gave no picture".to_owned())?;
        write(&folder, &game, taken, &png).map_err(|e| format!("{}: {e}", folder.display()))
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        let result = task.await.and_then(|r| r);
        cx.update(|cx| match result {
            Ok(path) => {
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                notifications::with_action(
                    cx,
                    format!("Saved the screenshot \"{name}\"."),
                    "Open Folder",
                    move |_, cx| cx.reveal_path(&path),
                );
            }
            Err(e) => target::log(cx, format!("[error] The screenshot was not saved: {e}")),
        });
    })
    .detach();
}

/// The Game view's button for it.
pub fn button() -> impl gpui_kit::IntoElement {
    use gpui_kit::StatefulInteractiveElement;
    parts::action_button("game-screenshot", crate::base::icons::DEVICE_CAMERA)
        .tooltip(parts::command_tooltip("Save Screenshot", SAVE))
        .on_click(|_, window, cx| commands::execute(SAVE, window, cx))
}

pub fn activate(cx: &mut App) {
    configuration::register(
        cx,
        Section {
            id: "console",
            title: "General Settings",
            order: 0,
            parent: Some(crate::contrib::packs::EMULATORS_SECTION),
            settings: vec![
                Setting::new(
                    FOLDER,
                    Kind::String,
                    json!(""),
                    "The folder Save Screenshot puts the game's screen in, as PNG files. Empty: \"Code Designer Studio\" in your Pictures folder.",
                )
.example(r#"C:\Screenshots"#)
                .browse(Browse::Folder)
                .order(4),
            ],
        },
    );
    commands::register(
        cx,
        Command::new(SAVE, "Save Screenshot", |_, cx| save(cx))
            .category("Run")
            .enabled(target::is_connected),
    );
    menus::register(cx, MenuEntry::new("run", "2_states", 6., SAVE));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_writes_over_another_screenshot() {
        let dir = std::env::temp_dir().join(format!("cds-shots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let one = write(&dir, "Ratchet: Up/Down", 0, b"1").unwrap();
        let two = write(&dir, "Ratchet: Up/Down", 0, b"2").unwrap();
        assert_eq!(std::fs::read(&one).unwrap(), b"1");
        assert_eq!(std::fs::read(&two).unwrap(), b"2");
        let name = one.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("Ratchet_ Up_Down ") && name.ends_with(".png"));
        assert!(two.to_string_lossy().ends_with(" (2).png"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_names_the_pictures_folder() {
        assert!(pictures().is_some_and(|p| p.is_absolute()));
    }
}
