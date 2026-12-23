//! Maps of other games. Each reads its own files and answers in the terms of SOCOM II's, so the pages and the tools
//! work on them too. A reader does not change: an edit answers the new bytes of the files it changes, and
//! [`Guest::with`] makes the reader that has them.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use serde_json::{Value, json};

use crate::{
    Res,
    convert::{
        Made,
        socom2::{Options, Templates},
    },
    matrix::{Matrix, Vec3, inverse},
    zipper::{
        character::Skeleton,
        edits::Changed,
        geo::Instance,
        model::Chunk,
        motion::Clip,
        package::Model,
        points::Point,
        texture::{Header, Texture},
    },
};

/// One of the maps or missions a package holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub id: String,
    /// What it is, to tell them apart in a list.
    pub about: String,
}

/// A texture in a list, with what is known without its pixels.
#[derive(Clone, Debug)]
pub struct Listed {
    pub name: String,
    /// What it is looked for in first.
    pub namespace: String,
    /// The file it is in.
    pub archive: String,
    pub header: Res<Header>,
}

/// A file to write: the one it was read from, and its new bytes.
pub struct Written {
    pub source: PathBuf,
    /// Its place among the others when several are written to a folder.
    pub place: String,
    pub data: Vec<u8>,
}

/// A path or a region of a map, to look at.
pub struct Outline {
    pub name: String,
    /// What it is for, and of what.
    pub about: String,
    pub is_region: bool,
    pub color: [u8; 3],
    pub lines: Vec<Vec<Vec3>>,
}

pub trait Guest: Send + Sync {
    fn game(&self) -> &'static str;
    /// What the names of its models start with in other games.
    fn short(&self) -> &'static str {
        "ca"
    }

    /// The file it is all in, when that is not the path it was opened by.
    fn source(&self) -> Option<&Path> {
        None
    }

    fn models(&self) -> &[Model];
    /// The model an instance's name means, which need not be in the list.
    fn resolve(&self, name: &str) -> Option<&Model>;
    fn mesh(&self, model: &Model) -> Res<Vec<Chunk>>;
    fn skeleton(&self, _model: &Model) -> Option<Skeleton> {
        None
    }
    /// A number that is another one when what a model draws has changed.
    fn stamp(&self, _model: (&str, usize)) -> usize {
        0
    }

    /// Whether textures of one name differ by the namespace of the model.
    fn by_namespace(&self) -> bool {
        false
    }
    fn textures(&self) -> Vec<Listed>;
    fn texture(&self, name: &str, prefer: Option<&str>) -> Res<Texture>;
    fn has_texture(&self, name: &str) -> bool {
        self.textures()
            .iter()
            .any(|t| t.name.eq_ignore_ascii_case(name))
    }
    /// As `stamp`, for the textures.
    fn texture_stamp(&self) -> usize {
        0
    }

    /// What the map places; none for a package without a map.
    fn instances(&self) -> Res<Vec<Instance>>;
    fn points(&self) -> Vec<Point>;
    /// The paths and regions the map has.
    fn outlines(&self) -> Vec<Outline> {
        Vec::new()
    }
    /// What the map's tables say, as `mission::tables` has it.
    fn tables(&self) -> Value {
        json!({ "hasReader": false })
    }
    /// The clips its characters move by.
    fn clips(&self) -> Vec<(String, Clip)> {
        Vec::new()
    }
    /// Its weapons by the names people know, and their models.
    fn weapons(&self) -> Vec<(String, String)> {
        Vec::new()
    }

    /// The maps it holds, when one is chosen from several.
    fn places(&self) -> Vec<Place> {
        Vec::new()
    }
    fn place(&self) -> Option<&str> {
        None
    }
    fn go(&self, id: &str) -> Res<Arc<dyn Guest>> {
        Err(format!("There is no map {id} in this package."))
    }

    /// The number of files in it.
    fn count(&self) -> usize;
    /// The bytes of a file as an edit names it.
    fn file(&self, name: &str) -> Option<Arc<[u8]>>;
    fn with(&self, name: &str, data: Arc<[u8]>) -> Res<Arc<dyn Guest>>;
    fn edit(&self, op: &Value) -> Res<(String, Changed, Value)>;
    /// A model as a pack for SOCOM II.
    fn to_socom2(&self, m: &Model, _: &Templates, _: &Options) -> Res<Made> {
        Err(format!("{} cannot be exported to SOCOM II.", m.name))
    }
    /// The files on disk that the edited ones are in, with their edits.
    fn save(&self, names: &[String]) -> Res<Vec<Written>>;
}

/// The instance an edit is about: by `placedIndex`, or by `instance`, its name.
pub fn instance_of<'a>(all: &'a [Instance], op: &Value) -> Res<(usize, &'a Instance)> {
    if let Some(i) = op["placedIndex"].as_u64() {
        let i = i as usize;
        let found = all.get(i).map(|x| (i, x));
        return found.ok_or_else(|| format!("The map has no thing {i}."));
    }
    let name = op["instance"].as_str().ok_or(
        "This edit needs \"placedIndex\" or \"instance\", the name of a thing in the map's scene.",
    )?;
    let is = |i: &Instance| i.name == name || i.path == name;
    let found = all.iter().position(is).map(|i| (i, &all[i]));
    found.ok_or_else(|| format!("The map has no thing named {name}."))
}

/// A placement that can be stored: finite, and with an inverse.
pub fn check_placement(m: &Matrix) -> Res<()> {
    let affine = [m[3], m[7], m[11], m[15]] == [0., 0., 0., 1.];
    if affine && m.iter().all(|v| v.is_finite()) && inverse(m).is_some() {
        Ok(())
    } else {
        Err("The placement flattens what it places, or is not one.".into())
    }
}

/// The edits a guest has none of.
pub fn unknown(game: &str, op: &Value, can: &str) -> String {
    let name = op["op"].as_str().unwrap_or_default();
    format!("{game} maps have no edit {name:?} here. They have {can}.")
}
