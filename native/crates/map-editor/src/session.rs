//! An open package with its unsaved edits, and what can be undone. An edit is JSON with an `op`, the same from the
//! page as from an AI, and changes nothing on disk until [`Session::save`].

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

use serde_json::{Value, json};

use crate::{
    Res,
    matrix::{Matrix, compose, inverse, multiply, position_of, scale_of, yaw_of},
    zipper::{
        edits::{self, Changed},
        geo::{At, Instance, Kind, Scene, is_sky},
        package::{File, ModelKind, Package, Role},
        points, save,
        texture::parse_header,
    },
};

/// More steps than this are forgotten, the oldest first: each keeps the files it changed.
const STEPS: usize = 200;

#[derive(Clone)]
struct Step {
    label: String,
    /// The files it changed, as they were on the other side of it.
    files: Vec<(String, Arc<[u8]>)>,
}

#[derive(Clone)]
pub struct Session {
    pub package: Package,
    /// The files as they are on disk.
    saved: HashMap<String, Arc<[u8]>>,
    modified: Option<SystemTime>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// Goes up with every change, so that what is made from the package knows when it is old.
    pub revision: u64,
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

impl Session {
    pub fn open(path: &Path) -> Res<Self> {
        let package = Package::open(path)?;
        Ok(Self {
            saved: files_of(&package),
            modified: modified(&package.source),
            package,
            undo: Vec::new(),
            redo: Vec::new(),
            revision: 0,
        })
    }

    pub fn path(&self) -> &Path {
        &self.package.source
    }

    /// Whether the file was written by something else since it was read.
    pub fn is_stale(&self) -> bool {
        self.package.is_zdb && modified(self.path()) != self.modified
    }

    /// The files with unsaved edits.
    pub fn dirty(&self) -> Vec<String> {
        self.package
            .files()
            .iter()
            .filter(|f| {
                self.saved
                    .get(&f.name)
                    .is_none_or(|s| !Arc::ptr_eq(s, &f.data) && *s != f.data)
            })
            .map(|f| f.name.clone())
            .collect()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|s| s.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|s| s.label.as_str())
    }

    fn swap(package: &mut Package, step: &Step) -> Res<Step> {
        let files = step
            .files
            .iter()
            .map(|(name, data)| Ok((name.clone(), package.replace(name, data.clone())?)))
            .collect::<Res<_>>()?;
        Ok(Step {
            label: step.label.clone(),
            files,
        })
    }

    /// Takes the last edit back; its label.
    pub fn undo(&mut self) -> Res<String> {
        let step = self.undo.pop().ok_or("There is nothing to undo.")?;
        self.redo.push(Self::swap(&mut self.package, &step)?);
        self.revision += 1;
        Ok(step.label)
    }

    pub fn redo(&mut self) -> Res<String> {
        let step = self.redo.pop().ok_or("There is nothing to redo.")?;
        self.undo.push(Self::swap(&mut self.package, &step)?);
        self.revision += 1;
        Ok(step.label)
    }

    // -- edits

    /// Makes one edit. `{"op": "batch", "ops": [...]}` makes several as one step: all of them, or none.
    pub fn edit(&mut self, op: &Value) -> Res<Value> {
        if op["dryRun"] == true {
            let mut trial = self.clone();
            let mut op = op.clone();
            op["dryRun"] = false.into();
            return Ok(json!({ "dryRun": true, "wouldDo": trial.edit(&op)? }));
        }
        let mut package = self.package.clone();
        let mut before: Vec<(String, Arc<[u8]>)> = Vec::new();
        let (mut labels, mut results) = (Vec::new(), Vec::new());
        let batch = op["op"] == "batch";
        let ops = if batch {
            op["ops"]
                .as_array()
                .filter(|o| !o.is_empty())
                .ok_or("A batch needs \"ops\", a list of edits.")?
                .as_slice()
        } else {
            std::slice::from_ref(op)
        };
        for (i, op) in ops.iter().enumerate() {
            let (label, changed, answer) = make(&package, op).map_err(|e| {
                if batch {
                    format!("Edit {} of the batch failed, so none was made. {e}", i + 1)
                } else {
                    e
                }
            })?;
            for (name, data) in changed {
                let old = package.replace(&name, data.into())?;
                if !before.iter().any(|(n, _)| *n == name) {
                    before.push((name, old));
                }
            }
            labels.push(label);
            results.push(answer);
        }
        let label = op["label"]
            .as_str()
            .map_or_else(|| labels.join("; "), str::to_owned);
        let changed: Vec<String> = before.iter().map(|(n, _)| n.clone()).collect();
        self.package = package;
        self.undo.push(Step {
            label: label.clone(),
            files: before,
        });
        if self.undo.len() > STEPS {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.revision += 1;
        let mut out = json!({
            "result": { "revision": self.revision, "description": label, "changed": changed },
        });
        if batch {
            out["results"] = results.into();
        } else if let Some(Value::Object(answer)) = results.pop() {
            out.as_object_mut().expect("an object").extend(answer);
        }
        Ok(out)
    }

    // -- saving

    /// Writes the changed files: over the package, or to `to`, which leaves the package's own unsaved.
    pub fn save(&mut self, to: Option<&Path>) -> Res<Vec<PathBuf>> {
        let over = to.is_none_or(|t| t == self.path());
        let dirty = self.dirty();
        if over && dirty.is_empty() {
            return Ok(Vec::new());
        }
        if over && self.is_stale() {
            return Err(format!(
                "{} was changed by something else since it was opened. Save to another file, or close it and open it again.",
                self.path().display()
            ));
        }
        let written = save::write(&self.package, &dirty, to)?;
        if over {
            self.saved = files_of(&self.package);
            self.modified = modified(self.path());
        }
        Ok(written)
    }

    /// Writes the changed files as a memory card pack.
    pub fn save_pack(&self, name: &str, dir: &Path, card: Option<&Path>) -> Res<Vec<PathBuf>> {
        let dirty = self.dirty();
        if dirty.is_empty() {
            return Err("There are no edits to put in a pack.".into());
        }
        save::write_pack(&self.package, &dirty, name, dir, card)
    }

    // -- what an AI reads

    pub fn status(&self, id: &str) -> Value {
        let mut kinds: HashMap<&str, usize> = HashMap::new();
        for m in self.package.models() {
            *kinds.entry(m.kind.name()).or_default() += 1;
        }
        json!({
            "session": id,
            "path": self.path(),
            "isZdb": self.package.is_zdb,
            "mapNamespace": self.package.namespace,
            "revision": self.revision,
            "dirty": self.dirty(),
            "canUndo": self.undo_label(),
            "canRedo": self.redo_label(),
            "entries": self.package.files().len(),
            "models": kinds,
        })
    }

    pub fn history(&self) -> Value {
        let list = |steps: &[Step]| -> Vec<Value> {
            steps
                .iter()
                .rev()
                .map(|s| {
                    let files: Vec<_> = s.files.iter().map(|(n, _)| n).collect();
                    json!({ "description": s.label, "changed": files })
                })
                .collect()
        };
        json!({
            "revision": self.revision,
            "dirty": self.dirty(),
            "undo": list(&self.undo),
            "redo": list(&self.redo),
        })
    }

    /// What the map places. `args`: kind, query, limit, offset.
    pub fn map_scene(&self, args: &Value) -> Res<Value> {
        let all = self.package.instances()?;
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for i in &all {
            *counts.entry(i.kind.name()).or_default() += 1;
        }
        let kind = args["kind"].as_str();
        let query = args["query"].as_str().unwrap_or_default().to_lowercase();
        let found: Vec<&Instance> = all
            .iter()
            .filter(|i| kind.is_none_or(|k| k == i.kind.name()))
            .filter(|i| {
                i.model.to_lowercase().contains(&query) || i.path.to_lowercase().contains(&query)
            })
            .collect();
        let offset = args["offset"].as_u64().unwrap_or(0) as usize;
        let limit = args["limit"].as_u64().unwrap_or(500).clamp(1, 5000) as usize;
        let page: Vec<Value> = found
            .iter()
            .skip(offset)
            .take(limit)
            .map(|i| {
                let (geo, clutter) = indices(i.at);
                json!({
                    "kind": i.kind.name(),
                    "model": i.model,
                    "instance": i.name,
                    "path": i.path,
                    "position": position_of(&i.matrix),
                    "yaw": yaw_of(&i.matrix),
                    "scale": scale_of(&i.matrix),
                    "matrix": i.matrix,
                    "geoIndex": geo,
                    "clutterIndex": clutter,
                    "resolved": i.resolved,
                })
            })
            .collect();
        let next = offset + page.len();
        Ok(json!({
            "sceneNamespace": self.package.map_file()?.namespace,
            "counts": counts,
            "matched": found.len(),
            "offset": offset,
            "returned": page.len(),
            "nextOffset": (next < found.len()).then_some(next),
            "instances": page,
        }))
    }

    pub fn map_points(&self) -> Res<Value> {
        let file = self.package.aimaps()?;
        let grid = points::grid(&file.data).ok_or("AIMAPS.MPS has no AI map.")?;
        let points: Vec<Value> = points::points(&file.data)
            .into_iter()
            .map(|p| {
                json!({
                    "name": p.name, "team": p.team, "kind": p.kind.name(),
                    "x": p.x, "y": p.y, "z": p.z, "cell": p.cell,
                })
            })
            .collect();
        Ok(json!({
            "grid": {
                "name": grid.name, "width": grid.width, "height": grid.height,
                "min": grid.min, "max": grid.max, "cellSize": [grid.scale_x, grid.scale_z],
            },
            "points": points,
        }))
    }

    pub fn list_models(&self, args: &Value) -> Value {
        let is = |key: &str, v: &str| args[key].as_str().is_none_or(|a| a.eq_ignore_ascii_case(v));
        let query = args["query"].as_str().unwrap_or_default().to_lowercase();
        self.package
            .models()
            .iter()
            .filter(|m| is("kind", m.kind.name()) && is("archive", &m.archive))
            .filter(|m| m.name.to_lowercase().contains(&query))
            .map(|m| {
                json!({
                    "archive": m.archive, "name": m.name, "kind": m.kind.name(),
                    "namespace": m.namespace, "size": m.size, "visuals": m.visuals,
                })
            })
            .collect()
    }

    pub fn describe_model(&self, name: &str, archive: Option<&str>) -> Res<Value> {
        let p = &self.package;
        let model = match archive {
            Some(a) => p.model(a, name),
            None => p
                .models()
                .iter()
                .find(|m| m.name == name)
                .or_else(|| p.resolve(name)),
        }
        .ok_or_else(|| format!("The package has no model {name}."))?;
        let chunks: Vec<Value> = p
            .mesh(model)?
            .into_iter()
            .map(|c| {
                json!({
                    "visual": c.visual, "node": c.node, "texture": c.texture,
                    "hasTexture": c.texture.as_deref().map(|t| p.has_texture(t)),
                    "vertices": c.positions.len(), "triangles": c.triangles.len(),
                    "hasColors": c.colors.is_some(), "blend": c.blend,
                })
            })
            .collect();
        let definition = p
            .definition(model)
            .map(|(f, node)| json!({ "file": f.name, "geoIndex": node }));
        Ok(json!({
            "archive": model.archive, "name": model.name, "kind": model.kind.name(),
            "size": model.size, "definition": definition, "chunks": chunks,
        }))
    }

    pub fn list_textures(&self) -> Value {
        self.package
            .textures()
            .map(|(name, data, f)| match parse_header(data) {
                Ok(h) => json!({
                    "name": name, "namespace": f.namespace, "archive": f.name,
                    "width": h.width, "height": h.height, "bpp": h.bits(), "palette": h.palette,
                }),
                Err(e) => json!({ "name": name, "archive": f.name, "problem": e }),
            })
            .collect()
    }

    /// Checks the map before it is saved or tried in the game.
    pub fn validate(&self, vram_budget: Option<u64>) -> Value {
        let p = &self.package;
        let mut v = Problems::default();
        let instances = p.instances().unwrap_or_else(|e| {
            v.add("error", "no-map-scene", e, json!({}));
            Vec::new()
        });
        let scene = p.map_file().ok().and_then(|f| f.zed().ok()).map(Scene::new);
        for i in &instances {
            let (geo, clutter) = indices(i.at);
            let at = json!({ "geoIndex": geo, "clutterIndex": clutter });
            let placed = matches!(i.kind, Kind::Reference | Kind::Clutter);
            if placed && !i.resolved {
                let text = format!(
                    "{} places {}, which the package does not have.",
                    i.name, i.model
                );
                v.add("error", "missing-model", text, at.clone());
            }
            if i.matrix.iter().any(|m| !m.is_finite()) {
                let text = format!("{} has a broken placement.", i.name);
                v.add("error", "bad-transform", text, at.clone());
            } else if scale_of(&i.matrix) < 1e-4 {
                let text = format!("{} has no size.", i.name);
                v.add("warning", "zero-scale", text, at.clone());
            }
            let At::Geo(node) = i.at else { continue };
            let solid = scene
                .as_ref()
                .is_none_or(|s| s.z.child(node, "di").is_some());
            let model = p.resolve(&i.model).map(|m| m.kind);
            if i.kind == Kind::Reference
                && !solid
                && !matches!(
                    model,
                    None | Some(ModelKind::Character | ModelKind::Weapon | ModelKind::Sky)
                )
            {
                let text = format!("{} is not solid.", i.name);
                v.add("info", "no-collision", text, at);
            }
        }
        self.validate_points(&instances, &mut v);
        let (count, bytes) = self.validate_textures(vram_budget, &mut v);
        json!({
            "ok": v.0.iter().all(|p| p["severity"] != "error"),
            "counts": v.counts(),
            "instances": instances.len(),
            "textures": count,
            "textureBytes": bytes,
            "problems": v.0,
        })
    }

    fn validate_points(&self, instances: &[Instance], v: &mut Problems) {
        let Ok(file) = self.package.aimaps() else {
            let text = "The package has no AIMAPS.MPS, so nobody can start.";
            return v.add("warning", "no-aimaps", text.into(), json!({}));
        };
        let points = points::points(&file.data);
        for (i, p) in points.iter().enumerate() {
            let same = |q: &points::Point| q.name.eq_ignore_ascii_case(&p.name);
            if !points[..i].iter().any(same) && points[i + 1..].iter().any(same) {
                let text = format!("More than one point is named {}.", p.name);
                v.add("error", "duplicate-point", text, json!({ "point": p.name }));
            }
        }
        if !points.iter().any(|p| p.kind == points::Kind::Start) {
            let text = "The map has no starts.";
            v.add("warning", "no-start", text.into(), json!({}));
        }
        let Some(grid) = points::grid(&file.data) else {
            return;
        };
        for i in instances.iter().filter(|i| {
            matches!(i.kind, Kind::Reference | Kind::Clutter)
                && !is_sky(&i.model)
                && !grid.contains(i.matrix[12], i.matrix[14])
        }) {
            let (geo, clutter) = indices(i.at);
            let text = format!("{} is outside the AI map.", i.name);
            let at = json!({ "geoIndex": geo, "clutterIndex": clutter });
            v.add("info", "outside-ai-map", text, at);
        }
    }

    fn validate_textures(&self, budget: Option<u64>, v: &mut Problems) -> (usize, u64) {
        let p = &self.package;
        let (mut count, mut bytes) = (0, 0);
        let mut names = std::collections::HashSet::new();
        for (name, data, _) in p.textures() {
            count += 1;
            bytes += data.len() as u64;
            names.insert(name.to_lowercase());
            if name.len() > 15 {
                let text = format!(
                    "{name} is longer than the 15 characters the game's models have for it."
                );
                v.add(
                    "warning",
                    "long-texture-name",
                    text,
                    json!({ "texture": name }),
                );
            }
        }
        if budget.is_some_and(|b| bytes > b) {
            let text = format!("The textures take {bytes} bytes.");
            v.add("warning", "vram-budget", text, json!({}));
        }
        for m in p
            .models()
            .iter()
            .filter(|m| matches!(m.kind, ModelKind::Prop | ModelKind::World | ModelKind::Sky))
        {
            let mut seen = Vec::new();
            for t in p
                .mesh(m)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|c| c.texture)
            {
                if names.contains(&t) || seen.contains(&t) {
                    continue;
                }
                let text = format!(
                    "{} is drawn with {t}, which the package does not have.",
                    m.name
                );
                v.add(
                    "error",
                    "missing-texture",
                    text,
                    json!({ "model": m.name, "texture": t }),
                );
                seen.push(t);
            }
        }
        (count, bytes)
    }
}

#[derive(Default)]
struct Problems(Vec<Value>);

impl Problems {
    fn add(&mut self, severity: &str, code: &str, message: String, about: Value) {
        let mut p = json!({ "severity": severity, "code": code, "message": message });
        if let (Some(p), Value::Object(about)) = (p.as_object_mut(), about) {
            p.extend(about.into_iter().filter(|(_, v)| !v.is_null()));
        }
        self.0.push(p);
    }

    fn counts(&self) -> HashMap<&str, usize> {
        let mut out = HashMap::new();
        for p in &self.0 {
            *out.entry(p["severity"].as_str().unwrap_or_default())
                .or_default() += 1;
        }
        out
    }
}

fn files_of(p: &Package) -> HashMap<String, Arc<[u8]>> {
    p.files()
        .iter()
        .map(|f| (f.name.clone(), f.data.clone()))
        .collect()
}

fn indices(at: At) -> (Option<usize>, Option<usize>) {
    match at {
        At::Geo(i) => (Some(i), None),
        At::Clutter(i) => (None, Some(i)),
    }
}

// -- the arguments of an edit

fn text<'a>(op: &'a Value, key: &str) -> Res<&'a str> {
    op[key]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| format!("This edit needs \"{key}\"."))
}

fn index(op: &Value, key: &str) -> Res<usize> {
    op[key]
        .as_u64()
        .map(|v| v as usize)
        .ok_or_else(|| format!("This edit needs \"{key}\", a number from the map's scene."))
}

fn numbers<const N: usize>(op: &Value, key: &str) -> Res<Option<[f32; N]>> {
    if op[key].is_null() {
        return Ok(None);
    }
    let read = || {
        let list = op[key].as_array().filter(|l| l.len() == N)?;
        let mut out = [0.; N];
        for (o, v) in out.iter_mut().zip(list) {
            *o = v.as_f64()? as f32;
        }
        out.iter().all(|v| v.is_finite()).then_some(out)
    };
    read()
        .map(Some)
        .ok_or_else(|| format!("\"{key}\" is a list of {N} numbers."))
}

fn position(op: &Value) -> Res<[f32; 3]> {
    numbers(op, "position")?.ok_or_else(|| "This edit needs \"position\", [x, y, z].".to_owned())
}

fn team(op: &Value) -> Res<Option<u8>> {
    match &op["team"] {
        Value::Null => Ok(None),
        v => v
            .as_u64()
            .and_then(|t| u8::try_from(t).ok())
            .map(Some)
            .ok_or_else(|| "A team is a number from 0 to 255.".to_owned()),
    }
}

fn node_name(op: &Value) -> Res<Option<&str>> {
    match &op["name"] {
        Value::Null => Ok(None),
        Value::String(s) if !s.trim().is_empty() && s.bytes().all(|b| b.is_ascii_graphic()) => {
            Ok(Some(s))
        }
        _ => Err("\"name\" is plain characters without spaces.".into()),
    }
}

/// `matrix`, or `position`, `yaw` and `scale`, of which what is left out stays as in `now`.
fn placement(op: &Value, now: &Matrix, uniform: bool) -> Res<Matrix> {
    if let Some(m) = numbers::<16>(op, "matrix")? {
        inverse(&m).ok_or("\"matrix\" flattens what it places.")?;
        return Ok(m);
    }
    let at = numbers(op, "position")?.unwrap_or(position_of(now));
    if op["yaw"].is_null() && op["scale"].is_null() {
        let mut m = *now;
        m[12..15].copy_from_slice(&at);
        return Ok(m);
    }
    let yaw = match &op["yaw"] {
        Value::Null => yaw_of(now),
        v => v.as_f64().ok_or("\"yaw\" is a number of degrees.")? as f32,
    };
    let scale: [f32; 3] = match &op["scale"] {
        Value::Null => {
            [0, 4, 8].map(|k| (now[k].powi(2) + now[k + 1].powi(2) + now[k + 2].powi(2)).sqrt())
        }
        Value::Number(n) => [n.as_f64().unwrap_or(0.) as f32; 3],
        _ => numbers(op, "scale")?.unwrap_or([1.; 3]),
    };
    if scale.iter().any(|s| s.is_nan() || *s <= 0.) {
        return Err("\"scale\" is more than 0.".into());
    }
    if uniform && scale.iter().any(|s| (s - scale[0]).abs() > scale[0] * 1e-3) {
        return Err("Clutter has one scale for all directions: give one number.".into());
    }
    let mut m = compose(at, yaw, 1.);
    for axis in 0..3 {
        for k in 0..3 {
            m[axis * 4 + k] *= scale[axis];
        }
    }
    Ok(m)
}

fn new_placement(op: &Value, uniform: bool) -> Res<Matrix> {
    if op["matrix"].is_null() {
        position(op)?;
    }
    placement(op, &crate::matrix::IDENTITY, uniform)
}

fn clutter_matrix(p: &Package, index: usize) -> Res<(String, Matrix)> {
    p.clutter()?
        .into_iter()
        .nth(index)
        .map(|c| (c.model, c.matrix))
        .ok_or_else(|| format!("There is no clutter {index}."))
}

/// The matrix that puts a node at `world` under its parent.
fn local(s: &Scene, node: usize, world: &Matrix) -> Res<Matrix> {
    let parent = inverse(&s.parent_matrix(node))
        .ok_or("What it is under has no size, so it cannot be placed.")?;
    Ok(multiply(&parent, world))
}

/// The placed prop nearest to a place, which a new one is made from.
fn nearest(p: &Package, s: &Scene, at: [f32; 3]) -> Res<usize> {
    let distance = |i: &Instance| -> f32 {
        position_of(&i.matrix)
            .iter()
            .zip(at)
            .map(|(a, b)| (a - b).powi(2))
            .sum()
    };
    p.instances()?
        .iter()
        .filter(|i| i.kind == Kind::Reference && !is_sky(&i.model))
        .filter_map(|i| match i.at {
            At::Geo(n) if s.z.child(n, "model_name").is_some() => Some((n, distance(i))),
            _ => None,
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(n, _)| n)
        .ok_or_else(|| "The map places no props yet, so there is none to copy.".to_owned())
}

/// What one edit does: its label, the files it changes, and what it answers.
fn make(p: &Package, op: &Value) -> Res<(String, Changed, Value)> {
    let none = || json!({});
    let scene = || -> Res<(&File, Scene)> {
        let f = p.map_file()?;
        Ok((f, Scene::new(f.zed()?)))
    };
    let node = |s: &Scene, i: usize| -> Res<usize> {
        s.is_node(i)
            .then_some(i)
            .ok_or_else(|| format!("{i} is not a node of the map's scene."))
    };
    let aimaps = |f: &dyn Fn(&[u8]) -> Res<Vec<u8>>| -> Res<Changed> {
        let file = p.aimaps()?;
        Ok(vec![(file.name.clone(), f(&file.data)?)])
    };
    match text(op, "op")? {
        "moveClutter" => {
            let i = index(op, "clutterIndex")?;
            let (model, now) = clutter_matrix(p, i)?;
            let m = placement(op, &now, true)?;
            Ok((
                format!("Move {model}"),
                edits::move_clutter(p, i, &m)?,
                none(),
            ))
        }
        "addClutter" => {
            let model = text(op, "model")?;
            let (changed, i) = edits::add_clutter(p, model, &new_placement(op, true)?)?;
            Ok((
                format!("Add {model}"),
                changed,
                json!({ "newClutterIndex": i }),
            ))
        }
        "deleteClutter" => {
            let i = index(op, "clutterIndex")?;
            let (model, _) = clutter_matrix(p, i)?;
            Ok((
                format!("Delete {model}"),
                edits::delete_clutter(p, i)?,
                none(),
            ))
        }
        kind @ ("moveInstance" | "duplicateInstance") => {
            let (f, s) = scene()?;
            let i = node(&s, index(op, "geoIndex")?)?;
            let world = placement(op, &s.matrix(i), false)?;
            let to = local(&s, i, &world)?;
            let name = &s.node(i).name;
            if kind == "moveInstance" {
                let changed = edits::move_node(p, &f.name, i, &to)?;
                return Ok((format!("Move {name}"), changed, none()));
            }
            let (changed, at) = edits::duplicate_node(p, &f.name, i, &to, node_name(op)?)?;
            Ok((
                format!("Duplicate {name}"),
                changed,
                json!({ "newGeoIndex": at }),
            ))
        }
        "placeInstance" => {
            let model = text(op, "model")?;
            let world = new_placement(op, false)?;
            let (f, s) = scene()?;
            let template = match op["templateGeoIndex"].is_null() {
                true => nearest(p, &s, position_of(&world))?,
                false => node(&s, index(op, "templateGeoIndex")?)?,
            };
            let to = local(&s, template, &world)?;
            let (changed, at) =
                edits::place_model(p, &f.name, template, model, &to, node_name(op)?)?;
            let from = json!({ "geoIndex": template, "name": s.node(template).name });
            Ok((
                format!("Place {model}"),
                changed,
                json!({ "newGeoIndex": at, "template": from }),
            ))
        }
        "deleteInstance" => {
            let (f, s) = scene()?;
            let i = node(&s, index(op, "geoIndex")?)?;
            let label = format!("Delete {}", s.node(i).name);
            Ok((label, edits::delete_node(p, &f.name, i)?, none()))
        }
        "movePoint" => {
            let name = text(op, "name")?;
            let [x, _, z] = position(op)?;
            let changed = aimaps(&|d| points::move_to(d, name, x, z))?;
            Ok((format!("Move {name}"), changed, none()))
        }
        "setPoint" => {
            let name = text(op, "name")?;
            let new_name = op["newName"].as_str();
            let (team, to) = (team(op)?, numbers::<3>(op, "position")?);
            let kind = op["kind"].as_str().map(points::Kind::parse).transpose()?;
            if new_name.is_none() && team.is_none() && kind.is_none() && to.is_none() {
                return Err("Give what to change: newName, team, kind or position.".into());
            }
            let changed = aimaps(&|d| {
                let d = points::update(d, name, new_name, team, kind)?;
                match to {
                    Some([x, _, z]) => points::move_to(&d, new_name.unwrap_or(name), x, z),
                    None => Ok(d),
                }
            })?;
            Ok((format!("Change {name}"), changed, none()))
        }
        "addPoint" => {
            let name = text(op, "name")?;
            let (kind, team) = (points::Kind::parse(text(op, "kind")?)?, team(op)?);
            let [x, _, z] = position(op)?;
            let changed = aimaps(&|d| points::add(d, name, kind, team, x, z))?;
            Ok((format!("Add {name}"), changed, none()))
        }
        "removePoint" => {
            let name = text(op, "name")?;
            let changed = aimaps(&|d| points::remove(d, name))?;
            Ok((format!("Delete {name}"), changed, none()))
        }
        other => Err(format!("There is no edit \"{other}\".")),
    }
}

/// Every palette with the textures drawn with it.
pub fn list_palettes(p: &Package) -> Value {
    let mut used: HashMap<(String, u32), Vec<&str>> = HashMap::new();
    for (name, data, f) in p.textures() {
        if let Some(id) = parse_header(data).ok().and_then(|h| h.palette) {
            used.entry((f.namespace.clone(), id))
                .or_default()
                .push(name);
        }
    }
    let mut out = Vec::new();
    for f in p.files().iter().filter(|f| f.role == Role::Palettes) {
        let Ok(z) = f.zed() else { continue };
        for (i, n) in z.nodes.iter().enumerate() {
            let Some(id) = n.name.strip_prefix("texpal_").and_then(|n| n.parse().ok()) else {
                continue;
            };
            let data = z.nodes[i + 1..].iter().take(3).find(|n| n.name == "buf");
            out.push(json!({
                "id": id,
                "namespace": f.namespace,
                "archive": f.name,
                "bits": if data.is_some_and(|d| d.data.len() >= 1024) { 32 } else { 16 },
                "textures": used.get(&(f.namespace.clone(), id)).cloned().unwrap_or_default(),
            }));
        }
    }
    out.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fixture::Folder, zipper::zdb::Archive};

    fn open(dir: &Folder) -> Session {
        Session::open(&dir.zdb()).unwrap()
    }

    fn at(s: &Session, path: &str) -> Instance {
        let all = s.package.instances().unwrap();
        all.into_iter().find(|i| i.path == path).unwrap()
    }

    fn geo(i: &Instance) -> usize {
        indices(i.at).0.unwrap()
    }

    #[test]
    fn edits_undo_and_redo_byte_for_byte() {
        let dir = Folder::new("undo");
        let mut s = open(&dir);
        let crate_1 = geo(&at(&s, "/worldmodel/crate_1"));
        let ops = [
            json!({ "op": "moveInstance", "geoIndex": crate_1, "position": [1, 2, 3], "yaw": 90 }),
            json!({ "op": "duplicateInstance", "geoIndex": crate_1, "name": "crate_9" }),
            json!({ "op": "placeInstance", "model": "tree", "position": [4, 0, 4], "scale": 2 }),
            json!({ "op": "deleteInstance", "geoIndex": crate_1 }),
            json!({ "op": "moveClutter", "clutterIndex": 0, "position": [9, 0, 9] }),
            json!({ "op": "addClutter", "model": "crate", "position": [5, 0, 5] }),
            json!({ "op": "deleteClutter", "clutterIndex": 0 }),
            json!({ "op": "movePoint", "name": "Alpha1", "position": [500, 0, 500] }),
            json!({ "op": "setPoint", "name": "Alpha1", "newName": "Alpha2", "team": 3 }),
            json!({ "op": "addPoint", "name": "New1", "kind": "start", "position": [5, 0, 5] }),
            json!({ "op": "removePoint", "name": "New1" }),
        ];
        let mut states = vec![files_of(&s.package)];
        for op in &ops {
            s.edit(op).unwrap_or_else(|e| panic!("{op}: {e}"));
            states.push(files_of(&s.package));
        }
        for state in states.iter().rev().skip(1) {
            s.undo().unwrap();
            assert_eq!(&files_of(&s.package), state);
        }
        assert!(s.dirty().is_empty() && s.undo().is_err());
        for state in &states[1..] {
            s.redo().unwrap();
            assert_eq!(&files_of(&s.package), state);
        }
    }

    #[test]
    fn a_new_prop_has_its_models_bounds_and_place() {
        let dir = Folder::new("place");
        let mut s = open(&dir);
        let op =
            json!({ "op": "placeInstance", "model": "crate", "position": [4, 5, 6], "yaw": 45 });
        let made = s.edit(&op).unwrap();
        let new = at(&s, "/worldmodel/crate");
        assert_eq!(made["newGeoIndex"], geo(&new));
        assert_eq!(new.model, "crate");
        assert_eq!(position_of(&new.matrix), [4., 5., 6.]);
        let z = s.package.map_file().unwrap().zed().unwrap();
        assert!(z.child(geo(&new), "di").is_some());
        // The two placed before it are not solid, this one is.
        let codes = s.validate(None)["problems"].clone();
        assert_eq!(
            codes
                .as_array()
                .unwrap()
                .iter()
                .filter(|p| p["code"] == "no-collision")
                .count(),
            2
        );
    }

    #[test]
    fn a_batch_is_one_step_or_nothing() {
        let dir = Folder::new("batch");
        let mut s = open(&dir);
        let good = json!({ "op": "moveClutter", "clutterIndex": 0, "position": [9, 0, 9] });
        let bad = json!({ "op": "deleteClutter", "clutterIndex": 99 });
        let failed = s.edit(&json!({ "op": "batch", "ops": [good, bad] }));
        assert!(failed.unwrap_err().contains("Edit 2"));
        assert!(s.dirty().is_empty() && s.revision == 0);

        let dry = json!({ "op": "batch", "dryRun": true, "ops": [good] });
        assert_eq!(s.edit(&dry).unwrap()["dryRun"], true);
        assert!(s.dirty().is_empty() && s.revision == 0);

        s.edit(&json!({ "op": "batch", "ops": [good, good] }))
            .unwrap();
        s.undo().unwrap();
        assert!(s.dirty().is_empty() && s.undo_label().is_none());
    }

    #[test]
    fn saves_over_itself_to_a_copy_and_as_a_pack() {
        let dir = Folder::new("save");
        let mut s = open(&dir);
        let original = std::fs::read(s.path()).unwrap();
        s.edit(&json!({ "op": "movePoint", "name": "Alpha1", "position": [500, 0, 500] }))
            .unwrap();

        let copy = dir.0.join("copy.ZDB");
        s.save(Some(&copy)).unwrap();
        assert_eq!(s.dirty(), ["AIMAPS.MPS"]);
        assert_eq!(std::fs::read(s.path()).unwrap(), original);
        assert_eq!(
            Session::open(&copy).unwrap().package.points()[0].cell,
            [50, 50]
        );

        let card = dir.0.join("card");
        std::fs::create_dir(&card).unwrap();
        let written = s.save_pack("mtest", &dir.0, Some(&card)).unwrap();
        assert!(written[1].ends_with("BASCUS-97275MTEST/MTEST.CDB"));
        let pack = Archive::parse(&std::fs::read(&written[0]).unwrap()).unwrap();
        assert_eq!(pack.entries.len(), 1);
        assert_eq!(pack.entries[0].path, r"RUN\MP\TST\AIMAPS.MPS");
        assert!(s.save_pack("test", &dir.0, None).is_err());

        s.save(None).unwrap();
        assert!(s.dirty().is_empty());
        assert_eq!(std::fs::read(dir.0.join("TST.ZDB.bak")).unwrap(), original);
        s.undo().unwrap();
        assert_eq!(s.dirty(), ["AIMAPS.MPS"]);
        s.save(None).unwrap();
        assert_eq!(std::fs::read(s.path()).unwrap(), original);
    }

    #[test]
    fn a_folder_saves_only_what_changed() {
        let dir = Folder::new("loose");
        let mut s = Session::open(&dir.loose()).unwrap();
        s.edit(&json!({ "op": "deleteClutter", "clutterIndex": 0 }))
            .unwrap();
        assert_eq!(
            s.save(None).unwrap(),
            [dir.0.join("TST").join("CLUTTER.ZAR")]
        );
        // The backup it left is not one of the map's files.
        assert_eq!(
            Session::open(&dir.0.join("TST"))
                .unwrap()
                .package
                .clutter()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn pages_the_scene_and_checks_the_map() {
        let dir = Folder::new("scene");
        let s = open(&dir);
        let page = s.map_scene(&json!({ "limit": 2 })).unwrap();
        assert_eq!(
            (&page["matched"], &page["nextOffset"]),
            (&json!(5), &json!(2))
        );
        let trees = s
            .map_scene(&json!({ "query": "tree", "kind": "clutter" }))
            .unwrap();
        assert_eq!(trees["returned"], 2);
        assert_eq!(s.validate(None)["ok"], true);
        assert_eq!(
            s.describe_model("crate", None).unwrap()["chunks"][0]["hasTexture"],
            true
        );
        assert_eq!(list_palettes(&s.package)[0]["textures"][0], "wood.tif");
        assert_eq!(s.list_textures()[0]["palette"], 7);
        assert_eq!(s.map_points().unwrap()["points"][0]["name"], "Alpha1");
    }

    #[test]
    fn refuses_what_makes_no_sense() {
        let dir = Folder::new("refuse");
        let mut s = open(&dir);
        for op in [
            json!({}),
            json!({ "op": "fly" }),
            json!({ "op": "moveClutter" }),
            json!({ "op": "moveClutter", "clutterIndex": 0, "scale": 0 }),
            json!({ "op": "moveClutter", "clutterIndex": 0, "scale": [1, 2, 1] }),
            json!({ "op": "moveClutter", "clutterIndex": 0, "position": [1, 2] }),
            json!({ "op": "moveInstance", "geoIndex": 1, "matrix": [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0] }),
            json!({ "op": "moveInstance", "geoIndex": 0, "position": [0, 0, 0] }),
            json!({ "op": "addClutter", "model": "nothing", "position": [0, 0, 0] }),
            json!({ "op": "setPoint", "name": "Alpha1" }),
            json!({ "op": "setPoint", "name": "Alpha1", "team": 300 }),
        ] {
            assert!(s.edit(&op).is_err(), "{op}");
        }
        assert!(s.dirty().is_empty());
    }
}
