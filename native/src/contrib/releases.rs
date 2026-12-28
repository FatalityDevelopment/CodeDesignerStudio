//! The releases of the programs packs name (the emulators, and what an extension brings beside its feature): which one
//! is the newest on GitHub, and installing it. An emulator of a console.json says where its releases are:
//! `"release": {"repo": "FatalityDevelopment/PX86", "asset": "PX86-*-win-x64.zip"}`.
//!
//! A repository is asked when the Consoles view or a pack's page shows, at most once an hour (Refresh asks at once). A
//! download is checked against the SHA-256 GitHub publishes for it, unpacked beside the installed version, and only
//! then takes its place, in `%APPDATA%\CodeDesignerStudio\emulators\<id>\<version>`. It is never run here. What a
//! program saved in its own folder (PX86's Devices) comes along to the next version, and stays when it is uninstalled.

use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use gpui_kit::{App, Global};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    base::{http, safe_file, storage},
    platform::output,
};

/// The answers, kept between starts.
const KEPT: &str = "packs.releases";
const HOUR: u64 = 3600;

/// Where a program's releases are.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    /// "owner/name" on GitHub.
    pub repo: String,
    /// The name of the file to install, with * and ?; without one, the zip for 64-bit Windows.
    pub asset: Option<String>,
}

impl Source {
    pub fn parse(v: &Value) -> Option<Self> {
        let repo = v["repo"].as_str()?;
        let part = |p: &str| {
            !p.is_empty()
                && !p.starts_with('.')
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        };
        let (owner, name) = repo.split_once('/')?;
        (part(owner) && part(name)).then(|| Self {
            repo: repo.to_owned(),
            asset: v["asset"].as_str().map(str::to_owned),
        })
    }

    pub fn page(&self) -> String {
        format!("https://github.com/{}", self.repo)
    }
}

/// A release, and its file for this PC.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub tag: String,
    pub file: String,
    pub size: u64,
    link: String,
    sha256: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Newest {
    Release(Release),
    /// Nothing is released yet.
    Nothing,
    /// There are releases, this the newest, but none with a file to install.
    NoFile(String),
}

/// What is known of a repository's releases.
#[derive(Clone, Debug, Default)]
pub struct Known {
    pub newest: Option<Newest>,
    pub checking: bool,
    pub error: Option<String>,
    at: u64,
}

#[derive(Default)]
struct Releases {
    /// By repository.
    known: HashMap<String, Known>,
    /// What an installation that runs is doing, by the program's id.
    jobs: HashMap<String, Arc<Mutex<String>>>,
}
impl Global for Releases {}

// ── The newest release ──────────────────────────────────────────────────────

/// The newest release in GitHub's list with a file to install. One marked as a pre-release counts only while there is
/// no other.
fn newest(list: &Value, source: &Source, program: &str) -> Newest {
    let published: Vec<&Value> = list
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["draft"] != true)
        .collect();
    let (early, full): (Vec<&Value>, Vec<&Value>) =
        published.iter().partition(|r| r["prerelease"] == true);
    let tag = |r: &Value| r["tag_name"].as_str().unwrap_or_default().to_owned();
    for r in full.into_iter().chain(early) {
        if let Some(file) = file_of(r, source, program) {
            return Newest::Release(Release {
                tag: tag(r),
                ..file
            });
        }
    }
    match published.first() {
        Some(r) => Newest::NoFile(tag(r)),
        None => Newest::Nothing,
    }
}

/// The file of a release to install: the one the pack names, else the zip for 64-bit Windows, else the program itself.
/// Only one with a published SHA-256.
fn file_of(release: &Value, source: &Source, program: &str) -> Option<Release> {
    let files: Vec<Release> = release["assets"]
        .as_array()?
        .iter()
        .filter_map(|a| {
            Some(Release {
                tag: String::new(),
                file: a["name"].as_str()?.to_owned(),
                size: a["size"].as_u64()?,
                link: a["browser_download_url"].as_str()?.to_owned(),
                sha256: a["digest"]
                    .as_str()?
                    .strip_prefix("sha256:")?
                    .to_lowercase(),
            })
        })
        .filter(|f| f.link.starts_with("https://"))
        .collect();
    let find =
        |fits: &dyn Fn(&str) -> bool| files.iter().find(|f| fits(&f.file.to_lowercase())).cloned();
    let zip = |n: &str| n.ends_with(".zip");
    if let Some(pattern) = &source.asset {
        return find(&|n| super::packs::glob_matches(pattern, n));
    }
    let x64 = |n: &str| ["x64", "x86_64", "amd64"].iter().any(|a| n.contains(a));
    find(&|n| zip(n) && n.contains("win") && x64(n))
        .or_else(|| find(&|n| zip(n) && n.contains("win")))
        .or_else(|| find(&|n| n == program.to_lowercase()))
        .or_else(|| {
            let mut zips = files.iter().filter(|f| zip(&f.file.to_lowercase()));
            zips.next().filter(|_| zips.next().is_none()).cloned()
        })
}

fn ask(source: &Source, program: &str) -> Result<Newest, String> {
    let url = format!(
        "https://api.github.com/repos/{}/releases?per_page=20",
        source.repo
    );
    let mut answer = http::agent()
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|_| "GitHub could not be reached.".to_owned())?;
    match answer.status().as_u16() {
        200 => {}
        403 | 429 => return Err("GitHub is limiting requests: try again in an hour.".into()),
        404 => return Err(format!("{} is not public, or gone.", source.repo)),
        other => return Err(format!("GitHub answered {other}.")),
    }
    let text = answer
        .body_mut()
        .read_to_string()
        .map_err(|_| "GitHub's answer broke off.".to_owned())?;
    let list = serde_json::from_str(&text).map_err(|_| "GitHub's answer was not understood.")?;
    Ok(newest(&list, source, program))
}

/// A version's numbers, and what follows them ("v1.0.2a": 1, 0, 2 and "a").
fn version(tag: &str) -> Option<(Vec<u64>, String)> {
    let from = tag.find(|c: char| c.is_ascii_digit())?;
    let tag = tag[from..].split('+').next().unwrap_or_default();
    let end = tag
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(tag.len());
    let mut numbers: Vec<u64> = tag[..end]
        .split('.')
        .filter_map(|n| n.parse().ok())
        .collect();
    while numbers.last() == Some(&0) {
        numbers.pop();
    }
    let rest = tag[end..].trim_start_matches(['-', '.']).to_lowercase();
    Some((numbers, rest))
}

/// Whether release `new` comes after `old`. Letters after the numbers mark one before the release itself: 1.0a, 1.0b,
/// 1.0, 1.0.1a.
pub fn is_newer(new: &str, old: &str) -> bool {
    let (Some((n, n_rest)), Some((o, o_rest))) = (version(new), version(old)) else {
        return new != old;
    };
    // "rc10" comes after "rc9".
    let key = |rest: &str| (rest.is_empty(), rest.len(), rest.to_owned());
    let letters =
        |rest: &str| -> String { rest.chars().take_while(|c| !c.is_ascii_digit()).collect() };
    let order = n.cmp(&o).then_with(|| {
        if n_rest.is_empty() || o_rest.is_empty() || letters(&n_rest) == letters(&o_rest) {
            key(&n_rest).cmp(&key(&o_rest))
        } else {
            n_rest.cmp(&o_rest)
        }
    });
    order == Ordering::Greater
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn to_json(known: &HashMap<String, Known>) -> Value {
    let one = |k: &Known| {
        let newest = match k.newest.as_ref()? {
            Newest::Release(r) => {
                json!({"tag": r.tag, "file": r.file, "size": r.size, "link": r.link, "sha256": r.sha256})
            }
            Newest::Nothing => json!({}),
            Newest::NoFile(tag) => json!({ "tag": tag }),
        };
        Some(json!({"at": k.at, "newest": newest}))
    };
    known
        .iter()
        .filter_map(|(repo, k)| Some((repo.clone(), one(k)?)))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

fn from_json(v: &Value) -> HashMap<String, Known> {
    let one = |v: &Value| {
        let n = &v["newest"];
        let text = |k: &str| n[k].as_str().map(str::to_owned);
        let newest = match (text("tag"), text("link")) {
            (Some(tag), Some(link)) => Newest::Release(Release {
                tag,
                link,
                file: text("file")?,
                size: n["size"].as_u64()?,
                sha256: text("sha256")?,
            }),
            (Some(tag), None) => Newest::NoFile(tag),
            _ => Newest::Nothing,
        };
        Some(Known {
            newest: Some(newest),
            at: v["at"].as_u64()?,
            ..Known::default()
        })
    };
    v.as_object()
        .into_iter()
        .flatten()
        .filter_map(|(repo, v)| Some((repo.clone(), one(v)?)))
        .collect()
}

pub fn known(cx: &App, source: &Source) -> Known {
    cx.try_global::<Releases>()
        .and_then(|r| r.known.get(&source.repo).cloned())
        .unwrap_or_default()
}

/// Asks about the repositories not asked in the last hour, or about all of them. Each comes with its program's file name.
pub fn check(sources: Vec<(Source, String)>, all: bool, cx: &mut App) {
    // The tests stay off the network.
    if cfg!(test) {
        return;
    }
    if !cx.has_global::<Releases>() {
        cx.set_global(Releases {
            known: storage::get(KEPT)
                .map(|v| from_json(&v))
                .unwrap_or_default(),
            ..Releases::default()
        });
    }
    let now = now();
    for (source, program) in sources {
        let known = &mut cx.global_mut::<Releases>().known;
        let k = known.entry(source.repo.clone()).or_default();
        if k.checking || (!all && now.saturating_sub(k.at) < HOUR && k.at <= now) {
            continue;
        }
        k.checking = true;
        let repo = source.repo.clone();
        let answer = cx
            .background_executor()
            .spawn(async move { ask(&source, &program) });
        cx.spawn(async move |cx| {
            let answer = answer.await;
            cx.update(|cx| {
                let known = &mut cx.global_mut::<Releases>().known;
                let k = known.entry(repo).or_default();
                k.checking = false;
                k.at = now;
                k.error = None;
                match answer {
                    Ok(n) => k.newest = Some(n),
                    Err(e) => k.error = Some(e),
                }
                let kept = to_json(known);
                storage::set(KEPT, kept);
                cx.refresh_windows();
            });
        })
        .detach();
    }
}

// ── Installed programs ──────────────────────────────────────────────────────

/// What Studio installed, as `installed.json` keeps it.
#[derive(Clone, Debug, PartialEq)]
pub struct Installed {
    pub version: String,
    pub program: PathBuf,
    pub dir: PathBuf,
    /// The files that came with it, below `dir`: the others are the program's own. Empty when an earlier build
    /// installed it, which kept no list.
    files: Vec<String>,
}

fn root() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
        .join("CodeDesignerStudio")
        .join("emulators")
}

/// The version of `id` Studio installed, while its program is there.
pub fn installed(id: &str) -> Option<Installed> {
    installed_in(&root().join(id))
}

fn installed_in(home: &Path) -> Option<Installed> {
    let text = std::fs::read_to_string(home.join("installed.json")).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let i = Installed {
        version: v["version"].as_str()?.to_owned(),
        program: v["program"].as_str()?.into(),
        dir: v["dir"].as_str()?.into(),
        files: v["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| f.as_str().map(str::to_owned))
            .collect(),
    };
    i.program.is_file().then_some(i)
}

/// Whether `path` is in the folder Studio installs `id` to.
pub fn is_ours(id: &str, path: &str) -> bool {
    let below = |p: &Path| p.to_string_lossy().to_lowercase().replace('/', "\\");
    below(Path::new(path)).starts_with(&(below(&root().join(id)) + "\\"))
}

/// The files below `dir`, with `/`.
fn files_in(dir: &Path) -> std::io::Result<Vec<String>> {
    let mut out = Vec::new();
    let mut folders = vec![(dir.to_owned(), String::new())];
    while let Some((folder, below)) = folders.pop() {
        for e in std::fs::read_dir(folder)? {
            let e = e?;
            let name = format!("{below}{}", e.file_name().to_string_lossy());
            // A link is left alone: what it leads to is not the program's.
            let kind = e.file_type()?;
            if kind.is_dir() {
                folders.push((e.path(), name + "/"));
            } else if kind.is_file() {
                out.push(name);
            }
        }
    }
    Ok(out)
}

/// Moves a folder aside, which Windows refuses while a program in it runs.
fn set_aside(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let aside = dir.with_file_name(format!(
        ".old-{}",
        dir.file_name().unwrap_or_default().to_string_lossy()
    ));
    let refused = |e| format!("{name} is in use: close it, then try again ({e}).");
    if aside.exists() {
        std::fs::remove_dir_all(&aside).map_err(refused)?;
    }
    std::fs::rename(dir, &aside).map_err(refused)?;
    Ok(aside)
}

/// Puts the unpacked files in place as version `tag` of the program in `home`, with what the version before saved in its
/// folder. The version before stays until this one is complete.
fn put_in_place(
    home: &Path,
    unpacked: &Path,
    tag: &str,
    name: &str,
    program: &str,
) -> Result<Installed, String> {
    let text = |e: std::io::Error| e.to_string();
    let shipped = files_in(unpacked).map_err(text)?;
    let inside = shipped
        .iter()
        .filter(|f| {
            f.rsplit('/')
                .next()
                .is_some_and(|f| f.eq_ignore_ascii_case(program))
        })
        .min_by_key(|f| f.matches('/').count())
        .ok_or_else(|| format!("The release has no {program} in it."))?;
    let folder: String = tag
        .chars()
        .map(|c| match c {
            c if c.is_ascii_alphanumeric() || "-_.".contains(c) => c,
            _ => '_',
        })
        .collect();
    // Never a name of Studio's own (".old-1.0").
    let dir = home.join(folder.trim_start_matches('.'));
    let before = installed_in(home).filter(|i| i.dir.parent() == Some(home) && i.dir.is_dir());
    // After an uninstall, only what the program saved is left.
    let left = || {
        std::fs::read_dir(home)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_dir() && !e.file_name().to_string_lossy().starts_with('.'))
            .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
            .map(|e| e.path())
    };
    let old = before.as_ref().map(|i| i.dir.clone()).or_else(left);
    let aside = old.as_ref().map(|d| set_aside(d, name)).transpose()?;
    let finish = || -> Result<Installed, String> {
        if let Some(aside) = &aside {
            let came: HashSet<&String> = before.iter().flat_map(|i| &i.files).collect();
            for f in files_in(aside).map_err(text)? {
                let to = unpacked.join(&f);
                if !came.contains(&f) && !to.exists() {
                    if let Some(parent) = to.parent() {
                        std::fs::create_dir_all(parent).map_err(text)?;
                    }
                    std::fs::copy(aside.join(&f), &to)
                        .map_err(|e| format!("Keeping {name}'s {f}: {e}"))?;
                }
            }
        }
        if dir.exists() {
            return Err(format!("{} is in the way.", dir.display()));
        }
        std::fs::rename(unpacked, &dir).map_err(text)?;
        let made = Installed {
            version: tag.to_owned(),
            program: dir.join(inside.replace('/', std::path::MAIN_SEPARATOR_STR)),
            dir: dir.clone(),
            files: shipped.clone(),
        };
        let record = json!({
            "version": made.version, "program": made.program.display().to_string(),
            "dir": made.dir.display().to_string(), "files": made.files,
        });
        safe_file::write(&home.join("installed.json"), record.to_string().as_bytes()).map_err(
            |e| {
                let _ = std::fs::remove_dir_all(&dir);
                text(e)
            },
        )?;
        Ok(made)
    };
    let done = finish();
    if let (Some(aside), Some(old)) = (&aside, &old) {
        let _ = match done {
            Ok(_) => std::fs::remove_dir_all(aside),
            Err(_) => std::fs::rename(aside, old),
        };
    }
    done
}

/// Downloads `release` to `to`, and checks that it is the published file.
fn download(release: &Release, to: &Path, progress: &Mutex<String>) -> Result<(), String> {
    let failed = |e: String| format!("Downloading {} failed: {e}", release.file);
    let mut answer = http::download_agent()
        .get(&release.link)
        .call()
        .map_err(|e| failed(e.to_string()))?;
    if !answer.status().is_success() {
        return Err(failed(format!(
            "GitHub answered {}.",
            answer.status().as_u16()
        )));
    }
    // Never more than was published.
    let mut from = answer.body_mut().as_reader().take(release.size + 1);
    let mut file = std::fs::File::create(to).map_err(|e| failed(e.to_string()))?;
    let (mut hash, mut done) = (Sha256::new(), 0u64);
    let mut part = vec![0; 1 << 17];
    loop {
        let n = from.read(&mut part).map_err(|e| failed(e.to_string()))?;
        if n == 0 {
            break;
        }
        hash.update(&part[..n]);
        file.write_all(&part[..n])
            .map_err(|e| failed(e.to_string()))?;
        done += n as u64;
        *progress.lock().unwrap() = format!(
            "Downloading… {}%",
            (done * 100 / release.size.max(1)).min(100)
        );
    }
    let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if got != release.sha256 {
        return Err(format!(
            "{} is not the published file (its SHA-256 differs): nothing was installed.",
            release.file
        ));
    }
    Ok(())
}

/// Unpacks a zip with Windows' own tar, which refuses paths that leave the folder.
fn unpack(zip: &Path, to: &Path) -> Result<(), String> {
    let tar = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or("C:\\Windows".into()))
        .join("System32")
        .join("tar.exe");
    let mut command = std::process::Command::new(tar);
    command.arg("-xf").arg(zip).arg("-C").arg(to);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No console window.
        command.creation_flags(0x0800_0000);
    }
    let out = command
        .output()
        .map_err(|e| format!("Unpacking failed: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&out.stderr);
    Err(format!("Unpacking failed: {}", why.trim()))
}

fn fetch_and_install(
    id: &str,
    name: &str,
    program: &str,
    release: &Release,
    progress: &Mutex<String>,
) -> Result<Installed, String> {
    let home = root().join(id);
    let work = home.join(".download");
    let text = |e: std::io::Error| e.to_string();
    // Left by an installation that was cut short.
    if work.exists() {
        std::fs::remove_dir_all(&work).map_err(text)?;
    }
    let files = work.join("files");
    std::fs::create_dir_all(&files).map_err(text)?;
    let run = || {
        if release.file.to_lowercase().ends_with(".zip") {
            let zip = work.join("download.zip");
            download(release, &zip, progress)?;
            *progress.lock().unwrap() = "Unpacking…".into();
            unpack(&zip, &files)?;
        } else {
            download(release, &files.join(program), progress)?;
        }
        *progress.lock().unwrap() = "Installing…".into();
        put_in_place(&home, &files, &release.tag, name, program)
    };
    let done = run();
    let _ = std::fs::remove_dir_all(&work);
    done
}

/// What the installation of `id` is doing, while one runs.
pub fn progress(cx: &App, id: &str) -> Option<String> {
    let job = cx.try_global::<Releases>()?.jobs.get(id)?;
    Some(job.lock().unwrap().clone())
}

/// Installs `release` of the program, in place of the version Studio installed before; then `done`.
pub fn install(
    id: String,
    name: String,
    program: String,
    release: Release,
    done: impl FnOnce(&Installed, &mut App) + 'static,
    cx: &mut App,
) {
    let jobs = &mut cx.default_global::<Releases>().jobs;
    if jobs.contains_key(&id) {
        return;
    }
    let progress = Arc::new(Mutex::new("Downloading…".to_owned()));
    jobs.insert(id.clone(), progress.clone());
    let (job, title, tag) = (id.clone(), name.clone(), release.tag.clone());
    let work = cx
        .background_executor()
        .spawn(async move { fetch_and_install(&job, &name, &program, &release, &progress) });
    // The page shows how far it is.
    let shown = id.clone();
    cx.spawn(async move |cx| {
        while cx.update(|cx| {
            cx.refresh_windows();
            self::progress(cx, &shown).is_some()
        }) {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
        }
    })
    .detach();
    cx.spawn(async move |cx| {
        let result = work.await;
        cx.update(|cx| {
            cx.default_global::<Releases>().jobs.remove(&id);
            match result {
                Ok(i) => {
                    done(&i, cx);
                    output::log(cx, format!("Installed {title} {tag}: {}", i.dir.display()));
                }
                Err(e) => output::log(cx, format!("[error] Installing {title} {tag}: {e}")),
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

/// Removes the files Studio installed. Whether what the program saved in its folder is still there.
pub fn uninstall(id: &str, name: &str) -> Result<bool, String> {
    uninstall_in(&root().join(id), name)
}

fn uninstall_in(home: &Path, name: &str) -> Result<bool, String> {
    let i = installed_in(home).ok_or_else(|| format!("Studio did not install {name}."))?;
    if i.files.is_empty() || i.dir.parent() != Some(home) {
        return Err(format!(
            "An earlier build installed {name}: delete {} yourself, once you have what you need from it.",
            i.dir.display()
        ));
    }
    let aside = set_aside(&i.dir, name)?;
    let _ = std::fs::remove_file(home.join("installed.json"));
    for f in &i.files {
        let _ = std::fs::remove_file(aside.join(f));
    }
    remove_empty(&aside);
    let kept = aside.exists();
    if kept {
        std::fs::rename(&aside, &i.dir).map_err(|e| e.to_string())?;
    }
    Ok(kept)
}

/// Removes the folders with no file in them, `dir` too.
fn remove_empty(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            remove_empty(&e.path());
        }
    }
    // Refused while something is in it.
    let _ = std::fs::remove_dir(dir);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(asset: Option<&str>) -> Source {
        Source {
            repo: "a/b".into(),
            asset: asset.map(str::to_owned),
        }
    }

    fn release(tag: &str, early: bool, files: &[&str]) -> Value {
        let assets: Vec<Value> = files
            .iter()
            .map(|f| {
                json!({"name": f, "size": 3, "digest": "sha256:AB",
                    "browser_download_url": format!("https://github.com/{f}")})
            })
            .collect();
        json!({"tag_name": tag, "prerelease": early, "draft": false, "assets": assets})
    }

    #[test]
    fn versions_are_in_order() {
        let order = [
            "v1.0a",
            "v1.0.0",
            "1.0.1a",
            "v1.0.2a",
            "v1.0.2b",
            "v1.0.2-rc9",
            "v1.0.2-rc10",
            "v1.0.2",
            "v1.0.10",
            "b2.0.0",
        ];
        for (i, old) in order.iter().enumerate() {
            for (j, new) in order.iter().enumerate() {
                assert_eq!(is_newer(new, old), j > i, "{new} after {old}");
            }
        }
        assert!(!is_newer("v1.0", "1.0.0") && !is_newer("1.0.0+build", "1.0"));
        assert!(is_newer("nightly", "v1.0") && !is_newer("nightly", "nightly"));
    }

    #[test]
    fn picks_the_newest_release_with_a_file_to_install() {
        let px86 = [
            "PX86-1.0.2a-setup.exe",
            "PX86-1.0.2a-win-x64-without-dotnet.zip",
            "PX86-1.0.2a-win-x64.zip",
            "SHA256SUMS.txt",
        ];
        let found = |list: Value, s: &Source| match newest(&list, s, "ps2.exe") {
            Newest::Release(r) => format!("{} {}", r.tag, r.file),
            Newest::Nothing => "nothing".into(),
            Newest::NoFile(tag) => format!("{tag} has none"),
        };
        assert_eq!(
            found(
                json!([release("v1.0.2a", false, &px86)]),
                &source(Some("PX86-*-win-x64.zip"))
            ),
            "v1.0.2a PX86-1.0.2a-win-x64.zip"
        );
        let any = source(None);
        assert_eq!(found(json!([]), &any), "nothing");
        // A release whose files are not up yet, and a pre-release.
        let list = json!([
            release("v4", true, &["ps2-windows.zip"]),
            release("v3", false, &[]),
            release("v2", false, &["ps2-linux-x64.zip", "ps2-windows-x64.zip"]),
        ]);
        assert_eq!(found(list, &any), "v2 ps2-windows-x64.zip");
        let early = json!([release("b1", true, &["notes.txt", "PS2.exe"])]);
        assert_eq!(found(early, &any), "b1 PS2.exe");
        let linux = json!([release("v3", false, &["a-linux.zip", "b-linux.zip"])]);
        assert_eq!(found(linux, &any), "v3 has none");
        // Without a published SHA-256 a file cannot be checked.
        let mut unsigned = json!([release("v3", false, &["ps2-windows.zip"])]);
        unsigned[0]["assets"][0]["digest"] = Value::Null;
        assert_eq!(found(unsigned, &any), "v3 has none");
    }

    #[test]
    fn reads_a_source_and_keeps_the_answers() {
        assert!(Source::parse(&json!({"repo": "a/b.c"})).is_some());
        for bad in ["", "a", "a/b/c", "a/..", "a/b?x"] {
            assert!(Source::parse(&json!({ "repo": bad })).is_none(), "{bad}");
        }
        let one = |newest| Known {
            newest: Some(newest),
            at: 7,
            ..Known::default()
        };
        let list = json!([release("v1", false, &["x.zip"])]);
        let known: HashMap<String, Known> = [
            ("a/a", one(newest(&list, &source(None), "x.exe"))),
            ("a/b", one(Newest::Nothing)),
            ("a/c", one(Newest::NoFile("v2".into()))),
        ]
        .map(|(r, k)| (r.to_owned(), k))
        .into();
        let read = from_json(&to_json(&known));
        assert_eq!(read.len(), 3);
        for (repo, k) in known {
            assert_eq!((&read[&repo].newest, read[&repo].at), (&k.newest, 7));
        }
    }

    #[test]
    fn a_version_takes_the_place_of_the_one_before_and_keeps_what_was_saved() {
        let home = std::env::temp_dir().join(format!("studio-releases-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let put = |path: PathBuf, text: &str| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let read = |path: PathBuf| std::fs::read_to_string(path).ok();
        let install = |tag: &str, files: &[&str]| {
            let unpacked = home.join(".download/files");
            std::fs::create_dir_all(&unpacked).unwrap();
            for f in files {
                put(unpacked.join(f), tag);
            }
            let done = put_in_place(&home, &unpacked, tag, "Emu", "emu.exe");
            let _ = std::fs::remove_dir_all(home.join(".download"));
            done
        };
        let entries = || {
            let mut names: Vec<String> = std::fs::read_dir(&home)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        };
        let first = install("v1", &["bin/Emu.exe", "app/old.dll"]).unwrap();
        assert_eq!(installed_in(&home), Some(first.clone()));
        assert!(first.program.ends_with("v1/bin/Emu.exe"));
        put(first.dir.join("Devices/card.sav"), "mine");

        // A release without the program changes nothing.
        assert!(install("v2", &["readme.txt"]).is_err());
        assert_eq!(installed_in(&home), Some(first.clone()));

        // A program that runs keeps its files open.
        let open = std::fs::File::open(&first.program).unwrap();
        assert!(
            install("v2", &["bin/Emu.exe"])
                .unwrap_err()
                .contains("in use")
        );
        assert!(uninstall_in(&home, "Emu").is_err());
        drop(open);
        assert_eq!(installed_in(&home), Some(first));

        let second = install("v2", &["bin/Emu.exe", "app/new.dll"]).unwrap();
        assert_eq!(installed_in(&home), Some(second.clone()));
        assert_eq!(
            read(second.dir.join("Devices/card.sav")).as_deref(),
            Some("mine")
        );
        assert_eq!(read(second.dir.join("app/old.dll")), None);
        assert_eq!(entries(), ["installed.json", "v2"]);

        assert_eq!(uninstall_in(&home, "Emu"), Ok(true));
        assert_eq!(installed_in(&home), None);
        assert_eq!(files_in(&second.dir).unwrap(), ["Devices/card.sav"]);
        // Installed again, the saves are there.
        let third = install("v3", &["emu.exe"]).unwrap();
        assert_eq!(
            read(third.dir.join("Devices/card.sav")).as_deref(),
            Some("mine")
        );
        assert_eq!(entries(), ["installed.json", "v3"]);
        std::fs::remove_file(third.dir.join("Devices/card.sav")).unwrap();
        assert_eq!(uninstall_in(&home, "Emu"), Ok(false));
        assert!(entries().is_empty());
        let _ = std::fs::remove_dir_all(&home);
    }
}
