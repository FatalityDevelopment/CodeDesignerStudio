//! The open maps. The page and Claude's tools work on the same ones, so an edit by either shows in the other, and
//! undo takes back whichever was last.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui_kit::{App, AppContext, Context, Entity, Global};
use map_editor::{scene::Scene, session::Session};
use serde_json::Value;

pub struct Map {
    /// What tools call it: map1, map2…
    pub id: String,
    pub session: Session,
    /// It ready to draw; a moment behind an edit.
    pub scene: Option<Arc<Scene>>,
    /// Why there is no scene.
    pub problem: Option<String>,
    /// The files with unsaved edits.
    pub dirty: Vec<String>,
    /// How many tabs show it.
    pub pages: usize,
    /// The revision `scene` is of, once it is made.
    built: Option<u64>,
    building: bool,
}

#[derive(Default)]
struct Maps {
    list: Vec<Entity<Map>>,
    count: usize,
}
impl Global for Maps {}

pub fn list(cx: &App) -> Vec<Entity<Map>> {
    cx.try_global::<Maps>()
        .map(|m| m.list.clone())
        .unwrap_or_default()
}

fn at(path: &Path, cx: &App) -> Option<Entity<Map>> {
    list(cx)
        .into_iter()
        .find(|m| m.read(cx).session.path() == path)
}

/// The map a tool means: by its id or path, or the only one there is.
pub fn find(name: Option<&str>, cx: &App) -> Result<Entity<Map>, String> {
    let all = list(cx);
    let Some(name) = name else {
        return match all.as_slice() {
            [one] => Ok(one.clone()),
            [] => Err("No map is open: use assets_open.".into()),
            _ => Err("Several maps are open: pass session (assets_sessions lists them).".into()),
        };
    };
    all.into_iter()
        .find(|m| {
            let m = m.read(cx);
            m.id == name || m.session.path() == Path::new(name)
        })
        .ok_or_else(|| {
            format!("No map {name} is open: assets_sessions lists them, assets_open opens one.")
        })
}

/// Opens a map, or finds it open. One that was changed on disk since, and has no edits here, is read again.
pub fn open(
    path: PathBuf,
    cx: &mut App,
    done: impl FnOnce(Result<Entity<Map>, String>, &mut App) + 'static,
) {
    if let Some(map) = at(&path, cx) {
        let m = map.read(cx);
        if !m.dirty.is_empty() || !m.session.is_stale() {
            return done(Ok(map), cx);
        }
    }
    let read = cx
        .background_executor()
        .spawn(async move { Session::open(&path) });
    cx.spawn(async move |cx| {
        let read = read.await;
        cx.update(|cx| match read {
            Ok(session) => {
                let map = add(session, cx);
                done(Ok(map), cx)
            }
            Err(e) => done(Err(e), cx),
        });
    })
    .detach();
}

fn add(mut session: Session, cx: &mut App) -> Entity<Map> {
    session.prefabs = prefab_folder();
    // Another may have opened it meanwhile, or it is read again.
    if let Some(map) = at(session.path(), cx) {
        map.update(cx, |m, cx| {
            if m.dirty.is_empty() && m.session.is_stale() {
                let revision = m.session.revision + 1;
                m.session = session;
                m.session.revision = revision;
                m.scene = None;
                m.changed(cx);
            }
        });
        return map;
    }
    let maps = cx.default_global::<Maps>();
    maps.count += 1;
    let id = format!("map{}", maps.count);
    let map = cx.new(|cx| {
        let mut map = Map {
            id,
            session,
            scene: None,
            problem: None,
            dirty: Vec::new(),
            pages: 0,
            built: None,
            building: false,
        };
        map.changed(cx);
        map
    });
    cx.global_mut::<Maps>().list.push(map.clone());
    map
}

/// Where prefabs are kept, for every map.
pub fn prefab_folder() -> Option<PathBuf> {
    let data = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(data).join("CodeDesignerStudio/map-prefabs"))
}

/// Forgets a map, with its unsaved edits.
pub fn close(map: &Entity<Map>, cx: &mut App) {
    cx.default_global::<Maps>().list.retain(|m| m != map);
}

impl Map {
    pub fn edit(&mut self, op: &Value, cx: &mut Context<Self>) -> Result<Value, String> {
        let answer = self.session.edit(op)?;
        self.changed(cx);
        Ok(answer)
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) -> Result<String, String> {
        let label = self.session.undo()?;
        self.changed(cx);
        Ok(label)
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) -> Result<String, String> {
        let label = self.session.redo()?;
        self.changed(cx);
        Ok(label)
    }

    pub fn save(
        &mut self,
        to: Option<&Path>,
        cx: &mut Context<Self>,
    ) -> Result<Vec<PathBuf>, String> {
        let written = self.session.save(to)?;
        self.dirty = self.session.dirty();
        cx.notify();
        Ok(written)
    }

    /// Whether the scene is of the map as it is now.
    pub fn is_current(&self) -> bool {
        self.built == Some(self.session.revision)
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.dirty = self.session.dirty();
        self.build(cx);
        cx.notify();
    }

    /// Makes the scene, off the UI thread, and again when the map changed meanwhile.
    fn build(&mut self, cx: &mut Context<Self>) {
        if self.building || self.is_current() {
            return;
        }
        self.building = true;
        let (package, before) = (self.session.package.clone(), self.scene.clone());
        let revision = self.session.revision;
        let made = cx
            .background_executor()
            .spawn(async move { Scene::build(&package, before.as_deref()) });
        cx.spawn(async move |this, cx| {
            let made = made.await;
            let _ = this.update(cx, |this, cx| {
                this.building = false;
                this.built = Some(revision);
                match made {
                    Ok(scene) => {
                        this.scene = Some(Arc::new(scene));
                        this.problem = None;
                    }
                    Err(e) => {
                        this.scene = None;
                        this.problem = Some(e);
                    }
                }
                this.build(cx);
                cx.notify();
            });
        })
        .detach();
    }
}
