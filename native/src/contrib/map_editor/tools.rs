//! The Map Editor's MCP server: what Claude can do with a map. The tools have the names and arguments they had in the
//! SOCOM Map Builder, and work on the maps that are open here, so what Claude changes shows on the page at once.

use std::{path::PathBuf, sync::Arc, time::Duration};

use gpui_kit::{App, Entity};
use map_editor::{
    matrix::{Vec3, position_of},
    models, ops, prefabs,
    render::{self, Camera, Light, View},
    scene::{Layer, Scene, Target},
    session,
    zipper::{collision, geo::At, mission},
};
use serde_json::{Value, json};

use super::{
    FEATURE,
    maps::{self, Map},
};
use crate::{
    base::base64::encode as base64,
    platform::ai_tools::{
        self, AiServer, AiTool, Answer, Risk, arg, array, boolean, count, flag, need, number,
        object, string,
    },
};

const INSTRUCTIONS: &str = "The Map Editor of Code Designer Studio: SOCOM II maps (a .ZDB, or a folder with its files). \
Start with assets_sessions for what the user has open, or assets_open a path. assets_map_scene lists what the map places \
with the geoIndex or clutterIndex edits take; deleting, copying or placing shifts the indices after it, so read them again \
afterwards. Make changes with assets_edit (several at once with op batch, one undo step); they show in the user's window at \
once and are only written by assets_save, which needs the user's word. Look at the result with assets_view, and run \
assets_validate before saving. Y is up; positions are [x, y, z]; yaw is in degrees about Y.";

const MODEL_EDITS: &str = "\n\
Models (archive? names the file when several have the name; chunks? are the geometryOffsets of assets_model_mesh, all when left out):\n\
- {op: setVertices, model, chunks: [{geometryOffset, vertices: [{i, position?, uv?, color?, normal?}]}]}; {op: transformVertices, model, \
translate?, rotate? (degrees about X, Y, Z), scale?, pivot?, matrix?, chunks?, vertices?: {geometryOffset: [i]}}; {op: flipFaces, model, \
chunks?}; {op: deleteFaces | duplicateFaces | extrudeFaces, model, faces: [{offset, triangles: [i]}], matrix?, distance?}\n\
- {op: addMesh, model, texture, visual?, replace?, simplify? (0.05 to 1), uvTile? (units a repeat) or uvScale?, and one of shapes, obj, objPath, \
mesh {positions, triangles, normals?, uvs?, colors?}, primitive {kind: cube | plane, size, center}}. shapes are {kind, material (0-7, a \
column of the texture made by addTexture's materials) or uvRect [u0, v0, u1, v1], ...}: lathe {profile: [[at, radius]], axis?, center?, \
segments?, squash?, caps?}, cylinder {start, end, radius, radiusEnd?, axis?}, ring {at, inner, outer, thickness}, sphere {radius, center, \
scale?}, box {min, max, radius?, puff?, lean?, faceUv?}, strap {path, width, thickness, around | outward}; each with subdivide?, crease?, noise?\n\
- {op: bakeLighting, model, scale? (0.5), tint?}: the map's light in its colours; {op: bakeOcclusion, model, strength?, distance?, rays?}; \
{op: tintVertexColors, model, multiply?, add?, alpha?, visual?, texture?} (128 is full colour)\n\
- {op: newProp | newWeapon, template, name}: a copy to change; {op: importModel, source (a package's path), name, archive?, targetArchive?, \
newName?}: with its textures; {op: fitBounds, model}: its box, after its shape changed; {op: hideVisual, model, visuals}\n\
Textures:\n\
- {op: addTexture, name, imagePath | pngBase64 | materials: [{color | light, dark?}], width?, height?, maxSize?, paletteId?, namespace?}; \
{op: replaceTexture, texture, imagePath | pngBase64, namespace?}; {op: importTexture, source, name, newName?}; {op: retexture, model, \
from, to, visual?}; {op: addPalette, imagePath}; {op: setPalette, archive, id, imagePath | colors: 256 [r, g, b, a]}\n\
- {op: paintTexture, model, texture, regions: [{parts: [names from assets_uv_layout] | all: true, color?, fill?, strength?, uv?: [u0, v0, u1, \
v1], grit?: {weave?, grime?, wear?, stitch?, scale?, seed?}}]}";

const EDITS: &str = "Makes one edit, which can be undone; nothing is written to disk until assets_save. op is an object:\n\
- {op: moveInstance, geoIndex, position?, yaw?, scale?, matrix?}: a placed prop, in the world's space\n\
- {op: duplicateInstance, geoIndex, position?, yaw?, scale?, name?}: answers newGeoIndex\n\
- {op: placeInstance, model, position, yaw?, scale?, name?, templateGeoIndex?}: a new prop of any of the package's models, \
made from the placed prop nearest to it; answers newGeoIndex\n\
- {op: deleteInstance, geoIndex}\n\
- {op: moveClutter, clutterIndex, position?, yaw?, scale?}, {op: addClutter, model, position, yaw?, scale?} (answers \
newClutterIndex), {op: deleteClutter, clutterIndex}: trees, bushes, grass and rocks, which have one scale for all directions\n\
- {op: movePoint, name, position}, {op: setPoint, name, newName?, team?, kind?, position?}, {op: addPoint, name, kind, \
position, team?}, {op: removePoint, name}: starts and waypoints; kind is start, waypoint or other; their height is the floor's\n\
- {op: setCollision, model, shape?: box | mesh | definition | none, boxes?: [{min, max}], like?, material?, bottom?}: what is \
solid of a model, wherever it is placed; {op: clearCollision, geoIndices? | visuals? | area?: [minX, minZ, maxX, maxZ] | all?, \
references?}: the world's own ground and walls, with the props' too for references: true\n\
- {op: traversalFace, geoIndex, profile: climb | ladder, side: +X | -X | +Z | -Z, or face from assets_map_actions}: makes a side \
climbable; {op: addLadder, position (its foot), top, yaw? (the way it faces, 0 is +Z), width?, name?}\n\
- {op: fitGrid, map?, floor?: lowest | highest}: sets where the AI can walk by what is solid now\n\
- {op: mapAction, row (-1 adds one), fields: {node: [name], range?: [n], elevation?, points?, team?, anim?: [..], valve?, bitmap?, \
descriptor?, type?, one_shot?: [], tcm?: []}, renamePlacement? (a prop's geoIndex, to give it the node's name)}, without fields it \
deletes the row; {op: clearActions, dangling?: true for only those on what is gone}\n\
- {op: mapTable, table, path, values}: one field of a mission table (assets_map_tables), as many values as it has and of their types; \
{op: mapText, key, text}\n\
- {op: placePrefab, prefab, position, yaw?}\n\
- {op: clearMap, props?, clutter?, world?, collision?, actions?: false to leave them, keepModels?, keepVisuals?}: a blank map; \
{op: pruneAssets, models?, textures?: false to leave them, keep?: [names]}: takes out what nothing uses\n\
- {op: batch, ops: [...]}: all of them as one step, or none when one fails; indices are those after the ones before it\n\
dryRun: true in any of them only tells what it would do. label names the step for undo.";

fn text(v: Value) -> String {
    v.to_string()
}

fn map(args: &Value, cx: &App) -> Result<Entity<Map>, String> {
    maps::find(arg(args, "session").as_deref(), cx)
}

/// A tool that reads a map and answers at once.
fn reads(
    name: &'static str,
    description: &'static str,
    mut properties: Value,
    required: &[&str],
    read: impl Fn(&Map, &Value) -> Result<Value, String> + 'static,
) -> AiTool {
    properties["session"] = session_arg();
    let input = object(properties, required);
    AiTool::sync(name, Risk::Read, description, input, move |args, cx| {
        let map = map(args, cx)?;
        read(map.read(cx), args).map(text)
    })
}

fn session_arg() -> Value {
    string("The map: its session id or path. Not needed while one is open.")
}

pub fn activate(cx: &mut App) {
    ai_tools::register_server(
        cx,
        AiServer {
            id: FEATURE,
            description: "The Map Editor: the AI opens SOCOM II maps, reads what they place, moves, copies, places and deletes it, \
                          looks at the result and saves it. It is on while the Map Editor pack is enabled.",
            instructions: INSTRUCTIONS,
            enabled: super::is_on,
        },
    );
    ai_tools::register_context(cx, context);
    for tool in tools() {
        ai_tools::register(cx, tool.on(FEATURE));
    }
}

/// What Claude is told with each message: the open maps.
fn context(cx: &App) -> Option<String> {
    let maps: Vec<String> = maps::list(cx)
        .iter()
        .map(|m| {
            let m = m.read(cx);
            let unsaved = if m.dirty.is_empty() {
                ""
            } else {
                ", unsaved edits"
            };
            format!("{} ({}{unsaved})", m.session.path().display(), m.id)
        })
        .collect();
    (super::is_on(cx) && !maps.is_empty())
        .then(|| format!("Open in the Map Editor: {}.", maps.join(", ")))
}

fn tools() -> Vec<AiTool> {
    let mut out = vec![
        AiTool::new(
            "assets_open",
            Risk::Write,
            "Opens a SOCOM II map in the Map Editor, for the user to see too: a .ZDB or .CDB, a folder with the map's files, or one of \
             those files. Answers its session id and what it holds. A map that is open already keeps its session and edits.",
            object(
                json!({ "path": string("The .ZDB, or the folder.") }),
                &["path"],
            ),
            |args, cx, done| {
                let path = match need(&args, "path") {
                    Ok(p) => PathBuf::from(p),
                    Err(e) => return done(Err(e), cx),
                };
                maps::open(path, cx, move |map, cx| {
                    let map = match map {
                        Ok(map) => map,
                        Err(e) => return done(Err(e), cx),
                    };
                    let path = map.read(cx).session.path().to_owned();
                    let window = cx.active_window().or_else(|| cx.windows().first().copied());
                    if let Some(window) = window {
                        let _ = window.update(cx, |_, window, cx| super::show(&path, window, cx));
                    }
                    let m = map.read(cx);
                    let status = m.session.status(&m.id);
                    done(Ok(text(status)), cx)
                })
            },
        ),
        AiTool::sync(
            "assets_sessions",
            Risk::Read,
            "The maps that are open, the user's among them: session id, path, revision, files with unsaved edits, what undo takes back.",
            object(json!({}), &[]),
            |_, cx| {
                let list: Value = maps::list(cx)
                    .iter()
                    .map(|m| {
                        let m = m.read(cx);
                        m.session.status(&m.id)
                    })
                    .collect();
                Ok(text(list))
            },
        ),
        reads(
            "assets_status",
            "A map's state: path, revision, files with unsaved edits, what undo and redo would do, and how many models of each kind it has.",
            json!({}),
            &[],
            |m, _| Ok(m.session.status(&m.id)),
        ),
        reads(
            "assets_history",
            "The edits that can be undone and redone, the last first, with the files each changed.",
            json!({}),
            &[],
            |m, _| Ok(m.session.history()),
        ),
        reads(
            "assets_map_scene",
            "What the map places: kind (model: the map itself; reference: a prop; clutter: trees, bushes, grass, rocks), model, position, \
             yaw, scale, matrix, and the geoIndex or clutterIndex assets_edit takes. When more match, nextOffset is where to go on.",
            json!({
                "kind": { "type": "string", "enum": ["model", "reference", "visuals", "clutter"], "description": "Only this kind." },
                "query": string("Only what has this in its model's name or path."),
                "limit": number("How many at most (default 500, up to 5000)."),
                "offset": number("Skip this many (a previous answer's nextOffset)."),
            }),
            &[],
            |m, args| m.session.map_scene(args),
        ),
        reads(
            "assets_map_points",
            "The map's starts and waypoints (name, team, kind, place, cell) and the AI map they are on, with its bounds.",
            json!({}),
            &[],
            |m, _| m.session.map_points(),
        ),
        reads(
            "assets_list_models",
            "The package's models: file, name, kind (prop, world, sky, weapon, character, library), size. A prop or library model can be placed.",
            json!({
                "kind": string("Only this kind."),
                "query": string("Only names with this in them."),
                "archive": string("Only this file's (M51_MDL.ZED)."),
            }),
            &[],
            |m, args| Ok(m.session.list_models(args)),
        ),
        reads(
            "assets_describe_model",
            "What a model draws: each part's texture and how many vertices and triangles, and where the scene defines it.",
            json!({ "model": string("Its name."), "archive": string("Its file, when several have the name.") }),
            &["model"],
            |m, args| {
                m.session
                    .describe_model(&need(args, "model")?, arg(args, "archive").as_deref())
            },
        ),
        reads(
            "assets_list_textures",
            "Every texture: name, file, size, bits a pixel, palette.",
            json!({}),
            &[],
            |m, _| Ok(m.session.list_textures()),
        ),
        reads(
            "assets_list_palettes",
            "Every palette: number, file, bits a colour, and the textures drawn with it.",
            json!({}),
            &[],
            |m, _| Ok(session::list_palettes(&m.session.package)),
        ),
        reads(
            "assets_validate",
            "Checks a map: props and clutter whose model is missing, broken placements, points of the same name, no starts, things \
             outside the AI map, props that are not solid, missing textures. ok is false when there are errors.",
            json!({ "vramBudget": number("Warn when the textures take more bytes than this.") }),
            &[],
            |m, args| {
                let budget = args["vramBudget"].as_u64();
                Ok(m.session.validate(budget))
            },
        ),
    ];
    out.extend(mission_tools());
    out.extend(prefab_tools());
    out.extend(model_tools());
    out.extend([texture(), uv_layout(), view()]);
    out.extend(changes());
    out
}

fn model_tools() -> Vec<AiTool> {
    let model = || {
        json!({
            "model": string("Its name."), "archive": string("Its file, when several have the name."),
        })
    };
    let mut mesh = model();
    mesh["arrays"] = boolean("Every vertex and face too: large.");
    let mut export = model();
    export["folder"] = string("Where to write it.");
    vec![
        reads(
            "assets_model_mesh",
            "A model's batches: geometryOffset (what edits take as a chunk), visual, texture, how many vertices and triangles. arrays: true \
             adds the positions, normals, uvs, colours (128 is full) and faces, in the model's space.",
            mesh,
            &["model"],
            |m, args| models::mesh_json(&m.session.package, args),
        ),
        AiTool::sync(
            "assets_export_obj",
            Risk::Write,
            "Writes a model as an .obj with its .mtl and its textures as .png into a folder.",
            {
                export["session"] = session_arg();
                object(export, &["model", "folder"])
            },
            |args, cx| {
                let map = map(args, cx)?;
                let package = &map.read(cx).session.package;
                let folder = PathBuf::from(need(args, "folder")?);
                let written = models::export_obj(package, ops::model_of(package, args)?, &folder)?;
                let names: Vec<_> = written.iter().map(|p| p.display().to_string()).collect();
                Ok(format!("Wrote {}.", names.join(", ")))
            },
        ),
        AiTool::sync(
            "mesh_refine_obj",
            Risk::Write,
            "Rounds an .obj into a new one: each face becomes 4 a level, sharp edges stay. Its groups, materials and texture places stay.",
            object(
                json!({
                    "inputPath": string("The .obj."),
                    "outputPath": string("The new .obj, which must not exist."),
                    "levels": number("1 (default) or 2."),
                    "crease": number("Edges sharper than this many degrees stay (default 105)."),
                    "strength": number("How much of the way to smooth, 0 to 1 (default 0.75)."),
                    "brushes": array(
                        "Shaping first, in order: {center, radius, scale}, each [x, y, z], with a soft edge.",
                        json!({ "type": "object" }),
                    ),
                }),
                &["inputPath", "outputPath"],
            ),
            |args, _| {
                let (from, to) = (need(args, "inputPath")?, need(args, "outputPath")?);
                let source = std::fs::read_to_string(&from).map_err(|e| format!("{from}: {e}"))?;
                let (obj, before, after) = models::round_obj(&source, args)?;
                let mut file = std::fs::File::create_new(&to).map_err(|e| format!("{to}: {e}"))?;
                std::io::Write::write_all(&mut file, obj.as_bytes())
                    .map_err(|e| format!("{to}: {e}"))?;
                Ok(text(
                    json!({ "outputPath": to, "before": before, "triangles": after }),
                ))
            },
        ),
    ]
}

fn uv_layout() -> AiTool {
    AiTool::pictured(
        "assets_uv_layout",
        Risk::Read,
        "Where a model draws a texture: the texture, dimmed, with the model's triangles on it in a colour for each part, and each part's \
         colour and place. Look at it before paintTexture or a new picture.",
        object(
            json!({
                "session": session_arg(), "model": string("Its name."), "texture": string("One of its textures."),
                "archive": string("The model's file, when several have the name."),
            }),
            &["model", "texture"],
        ),
        |args, cx, done| {
            let read = || {
                let map = map(&args, cx)?;
                let (p, about) = models::uv_layout(&map.read(cx).session.package, &args)?;
                Ok(Answer {
                    text: text(about),
                    png: png(p.width, p.height, p.rgba),
                })
            };
            let answer = read();
            done(answer, cx)
        },
    )
}

fn mission_tools() -> Vec<AiTool> {
    vec![
        reads(
            "assets_map_tables",
            "The map's mission: objectives, actors (who is there, with what model, weapons and gear, where they start), AI settings, \
             the world's light and fog, extents, cameras, valves, moving textures, and the texts they use. path is what mapTable takes. \
             With table, all of one table (vehicles.rdr) as it is stored: [atom, type, value or count, items].",
            json!({ "table": string("One table, whole.") }),
            &[],
            |m, args| {
                let p = &m.session.package;
                match arg(args, "table") {
                    Some(name) => mission::raw_table(p, &name),
                    None => mission::tables(p),
                }
            },
        ),
        reads(
            "assets_map_actions",
            "What can be acted on: doors, switches, places for a bomb. rows are the actions, targets the scene's nodes they can be on \
             (with the faces traversalFace takes), then the valves, animations and icons an action can name.",
            json!({ "query": string("Only targets with this in their path.") }),
            &[],
            |m, args| {
                let mut v = mission::actions(&m.session.package)?;
                let words = arg(args, "query").unwrap_or_default().to_lowercase();
                if let Some(list) = v["targets"].as_array_mut() {
                    list.retain(|t| {
                        let path = t["path"].as_str().unwrap_or_default();
                        path.to_lowercase().contains(&words)
                    });
                }
                Ok(v)
            },
        ),
        reads(
            "assets_map_collision",
            "What is solid: how many faces the world and the props have, the props with none, and the faces in an area. With model, that \
             model's own faces in its own space.",
            json!({
                "model": string("A model, for its own faces."),
                "area": array("[minX, minZ, maxX, maxZ]: only faces whose middle is in it.", json!({ "type": "number" })),
                "maxFaces": number("How many faces to list (default 200; 0 for only the counts)."),
            }),
            &[],
            |m, args| collision::describe(&m.session.package, args),
        ),
        reads(
            "assets_character_gear",
            "Which kinds of character are drawn with a model and what each carries and wears, and all the gear there is, with its bone and place.",
            json!({ "model": string("A character's model (MESH_seal_A_woodland).") }),
            &[],
            |m, args| {
                Ok(mission::character_gear(
                    &m.session.package,
                    arg(args, "model").as_deref(),
                ))
            },
        ),
        reads(
            "assets_weapons",
            "The game's weapons from the ZWEAPON.ZAR beside the map: name, model and every setting.",
            json!({}),
            &[],
            |m, _| Ok(mission::weapons(&m.session.package)),
        ),
    ]
}

fn prefab_tools() -> Vec<AiTool> {
    let folder =
        || maps::prefab_folder().ok_or_else(|| "There is no folder for prefabs.".to_owned());
    vec![
        AiTool::sync(
            "assets_list_prefabs",
            Risk::Read,
            "The prefabs: groups of props and clutter kept to be placed with the op placePrefab, in any map that has their models.",
            object(json!({}), &[]),
            move |_, _| Ok(text(prefabs::list(&folder()?))),
        ),
        AiTool::sync(
            "assets_save_prefab",
            Risk::Write,
            "Keeps placed props and clutter as a prefab.",
            object(
                json!({
                    "session": session_arg(),
                    "name": string("Its name: letters, digits, spaces, _, . and -."),
                    "geoIndices": array("The props.", json!({ "type": "integer" })),
                    "clutterIndices": array("The clutter.", json!({ "type": "integer" })),
                    "origin": array("[x, y, z] it is placed by; the middle on the ground unless given.", json!({ "type": "number" })),
                    "replace": boolean("Write over a prefab of the same name."),
                }),
                &["name"],
            ),
            move |args, cx| {
                let map = map(args, cx)?;
                let list = |key: &str, at: fn(usize) -> At| -> Vec<At> {
                    let all = args[key].as_array().into_iter().flatten();
                    all.filter_map(|v| v.as_u64().map(|v| at(v as usize)))
                        .collect()
                };
                let mut at = list("geoIndices", At::Geo);
                at.extend(list("clutterIndices", At::Clutter));
                let origin = place(args, "origin")?;
                let replace = flag(args, "replace") == Some(true);
                let p = &map.read(cx).session.package;
                prefabs::save(&folder()?, p, &need(args, "name")?, &at, origin, replace).map(text)
            },
        ),
        AiTool::sync(
            "assets_delete_prefab",
            Risk::Write,
            "Deletes a prefab for good. Maps it was placed in keep what was placed.",
            object(json!({ "name": string("Its name.") }), &["name"]),
            move |args, _| {
                let name = need(args, "name")?;
                prefabs::delete(&folder()?, &name)?;
                Ok(format!("Deleted {name}."))
            },
        ),
    ]
}

fn changes() -> Vec<AiTool> {
    let session = || json!({ "session": session_arg() });
    vec![
        AiTool::sync(
            "assets_edit",
            Risk::Write,
            Box::leak(format!("{EDITS}{MODEL_EDITS}").into_boxed_str()),
            object(
                json!({
                    "session": session_arg(),
                    "op": { "type": "object", "description": "The edit.", "properties": { "op": { "type": "string" } }, "required": ["op"] },
                }),
                &["op"],
            ),
            |args, cx| {
                map(args, cx)?
                    .update(cx, |m, cx| m.edit(&args["op"], cx))
                    .map(text)
            },
        ),
        AiTool::sync(
            "assets_undo",
            Risk::Write,
            "Takes back a map's last edit, whether the user or you made it.",
            object(session(), &[]),
            |args, cx| {
                let label = map(args, cx)?.update(cx, |m, cx| m.undo(cx))?;
                Ok(format!("Undone: {label}."))
            },
        ),
        AiTool::sync(
            "assets_redo",
            Risk::Write,
            "Makes the last undone edit again.",
            object(session(), &[]),
            |args, cx| {
                let label = map(args, cx)?.update(cx, |m, cx| m.redo(cx))?;
                Ok(format!("Made again: {label}."))
            },
        ),
        AiTool::sync(
            "assets_save",
            Risk::Write,
            "Writes a map's edits, only when the user asks. mode zdb (the default) writes the map: to outputPath, or over its own file, \
             which keeps the original once as .bak. mode pack writes a memory card pack <PACKNAME>.CDB with the changed files into the \
             folder outputPath, which the game loads instead of its own; folderCard is a folder memory card to put it on as well.",
            object(
                json!({
                    "session": session_arg(),
                    "mode": { "type": "string", "enum": ["zdb", "pack"], "description": "What to write." },
                    "outputPath": string("zdb: the file to write. pack: the folder."),
                    "packName": string("pack: its name, m and up to 6 letters and digits (mfrst)."),
                    "folderCard": string("pack: a folder memory card to put it on."),
                }),
                &[],
            ),
            |args, cx| {
                let map = map(args, cx)?;
                let to = arg(args, "outputPath").map(PathBuf::from);
                let written = if arg(args, "mode").as_deref() == Some("pack") {
                    let dir = to.ok_or("Pass outputPath, the folder the pack goes in.")?;
                    let card = arg(args, "folderCard").map(PathBuf::from);
                    let name = need(args, "packName")?;
                    map.read(cx)
                        .session
                        .save_pack(&name, &dir, card.as_deref())?
                } else {
                    map.update(cx, |m, cx| m.save(to.as_deref(), cx))?
                };
                if written.is_empty() {
                    return Ok("There were no edits to save.".into());
                }
                let names: Vec<_> = written.iter().map(|p| p.display().to_string()).collect();
                Ok(format!("Wrote {}.", names.join(", ")))
            },
        ),
        AiTool::sync(
            "assets_close",
            Risk::Write,
            "Closes a map you opened that the user has no tab of. With unsaved edits it needs discard: true, and the user's word.",
            object(
                json!({ "session": session_arg(), "discard": boolean("Lose its unsaved edits.") }),
                &["session"],
            ),
            |args, cx| {
                let map = map(args, cx)?;
                let unsaved = map.read(cx).dirty.len();
                if unsaved > 0 && flag(args, "discard") != Some(true) {
                    return Err(format!(
                        "It has unsaved edits in {unsaved} files. Save it, or pass discard: true when the user agrees to lose them."
                    ));
                }
                if map.read(cx).pages > 0 {
                    return Err(
                        "The user has it open in a tab; closing that closes the map.".into(),
                    );
                }
                maps::close(&map, cx);
                Ok("Closed.".into())
            },
        ),
    ]
}

/// A picture as MCP takes it.
fn png(width: usize, height: usize, rgba: Vec<u8>) -> Option<String> {
    let image = image::RgbaImage::from_raw(width as u32, height as u32, rgba)?;
    let mut out = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .ok()?;
    Some(base64(&out))
}

fn texture() -> AiTool {
    AiTool::pictured(
        "assets_texture",
        Risk::Read,
        "Shows a texture, with the palette the game draws it with.",
        object(
            json!({
                "session": session_arg(),
                "texture": string("Its name (oaktrunk.tif)."),
                "archive": string("The namespace to take it from when several have it (m51)."),
            }),
            &["texture"],
        ),
        |args, cx, done| {
            let read = || {
                let map = map(&args, cx)?;
                let from = arg(&args, "archive").map(|a| {
                    let a = a.to_lowercase();
                    a.split("_txr").next().unwrap_or_default().to_owned()
                });
                let package = &map.read(cx).session.package;
                let (t, namespace) = package.texture(&need(&args, "texture")?, from.as_deref())?;
                let h = &t.header;
                Ok(Answer {
                    text: text(json!({
                        "namespace": namespace, "width": h.width, "height": h.height, "bpp": h.bits(),
                        "palette": h.palette, "paletteFound": t.palette_found, "transparent": t.transparent,
                    })),
                    png: png(t.header.width, t.header.height, t.rgba),
                })
            };
            let answer = read();
            done(answer, cx)
        },
    )
}

/// An argument that is a place.
fn place(args: &Value, key: &str) -> Result<Option<Vec3>, String> {
    let Some(list) = args.get(key).filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let v: Vec<f32> = list
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_f64().map(|v| v as f32))
        .collect();
    v.try_into()
        .map(Some)
        .map_err(|_| format!("{key} is [x, y, z]."))
}

/// Where to look from, for `assets_view`.
fn camera(args: &Value, scene: &Scene) -> Result<Camera, String> {
    let mut camera = Camera::framing(scene.min, scene.max);
    if let Some(yaw) = args["yaw"].as_f64() {
        camera.yaw = yaw as f32;
    }
    if let Some(pitch) = args["pitch"].as_f64() {
        camera.pitch = (pitch as f32).clamp(-89., 89.);
    }
    let on = |target: &Target| scene.item(target).map(|i| scene.items[i].matrix);
    let index = |key: &str| args[key].as_u64().map(|i| i as usize);
    let at = match (index("geoIndex"), index("clutterIndex"), arg(args, "point")) {
        (Some(i), ..) => Some(At::Geo(i)),
        (_, Some(i), _) => Some(At::Clutter(i)),
        _ => None,
    };
    let mut target = place(args, "target")?;
    if let Some(at) = at {
        let i = scene.instances.iter().position(|i| i.at == at);
        let matrix = i.and_then(|i| on(&Target::Instance(i)));
        target = Some(position_of(
            &matrix.ok_or("That is not something the map draws.")?,
        ));
    } else if let Some(name) = arg(args, "point") {
        let i = scene.points.iter().position(|p| p.name == name);
        let matrix = i.and_then(|i| on(&Target::Point(i)));
        target = Some(position_of(
            &matrix.ok_or_else(|| format!("No point is named {name}."))?,
        ));
    }
    if let Some(eye) = place(args, "position")? {
        camera.eye = eye;
        if let Some(t) = target {
            camera.look_at(t);
        }
    } else if let Some(t) = target {
        let r = args["distance"].as_f64().unwrap_or(20.).max(1.) as f32 / 2.;
        camera.frame(t.map(|v| v - r / 1.8), t.map(|v| v + r / 1.8));
    } else if args.get("yaw").is_some() || args.get("pitch").is_some() {
        camera.frame(scene.min, scene.max);
    }
    Ok(camera)
}

fn view() -> AiTool {
    AiTool::pictured(
        "assets_view",
        Risk::Read,
        "Draws the map as it is now, with its unsaved edits, from where you say: from position towards target; round a target, geoIndex, \
         clutterIndex or point from distance away; or, with none of them, all of it from above. It does not move the user's view.",
        object(
            json!({
                "session": session_arg(),
                "position": array("Where to look from, [x, y, z].", number("")),
                "target": array("What to look at, [x, y, z].", number("")),
                "geoIndex": number("A placed prop to look at; it gets an outline."),
                "clutterIndex": number("A piece of clutter to look at; it gets an outline."),
                "point": string("A start or waypoint to look at."),
                "distance": number("How far from it (default 20)."),
                "yaw": number("The way to look, in degrees: 0 is along -Z, 90 along -X (default 35)."),
                "pitch": number("Degrees above the horizon (default -35: down)."),
                "collision": boolean("Show what is solid: floors green, walls orange."),
                "bright": boolean("Light it from the camera, for a dark map."),
                "sky": boolean("Draw the sky too."),
                "width": number("Pixels (default 960)."),
                "height": number("Pixels (default 600)."),
            }),
            &[],
        ),
        |args, cx, done| {
            let map = match map(&args, cx) {
                Ok(m) => m,
                Err(e) => return done(Err(e), cx),
            };
            cx.spawn(async move |cx| {
                // An edit just made may still be on its way to the scene.
                let mut ready = None;
                for _ in 0..600 {
                    ready = cx.update(|cx| {
                        let m = map.read(cx);
                        m.is_current().then(|| ready_view(&args, m))
                    });
                    if ready.is_some() {
                        break;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(50))
                        .await;
                }
                let ready = ready.unwrap_or_else(|| Err("The map is still being read.".into()));
                let answer = match ready {
                    Ok((scene, view)) => {
                        cx.background_executor()
                            .spawn(async move { picture(&scene, &view) })
                            .await
                    }
                    Err(e) => Err(e),
                };
                cx.update(|cx| done(answer, cx));
            })
            .detach();
        },
    )
}

fn ready_view(args: &Value, m: &Map) -> Result<(Arc<Scene>, View), String> {
    let scene = m.scene.clone().ok_or_else(|| {
        m.problem
            .clone()
            .unwrap_or("There is no map to draw.".into())
    })?;
    let at = |key: &str| args[key].as_u64().map(|i| i as usize);
    let selected = at("geoIndex")
        .map(At::Geo)
        .or(at("clutterIndex").map(At::Clutter))
        .and_then(|at| scene.instances.iter().position(|i| i.at == at))
        .map(Target::Instance);
    let side = |key, default| count(args, key, default).clamp(64, 2048) as usize;
    let view = View {
        camera: camera(args, &scene)?,
        size: [side("width", 960), side("height", 600)],
        background: super::viewport::BACKGROUND,
        hidden: [(Layer::Sky, "sky"), (Layer::Collision, "collision")]
            .into_iter()
            .filter(|(_, key)| flag(args, key) != Some(true))
            .map(|(l, _)| l)
            .collect(),
        light: match flag(args, "bright") {
            Some(true) => Light::Studio,
            _ => Light::Baked,
        },
        selected: selected.into_iter().collect(),
        outline: super::viewport::OUTLINE,
        ..View::default()
    };
    Ok((scene, view))
}

fn picture(scene: &Scene, view: &View) -> Result<Answer, String> {
    let frame = render::draw(scene, view);
    let [width, height] = frame.size;
    let mut rgba = frame.bgra;
    for p in rgba.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
    }
    let c = view.camera;
    Ok(Answer {
        text: text(json!({ "position": c.eye, "yaw": c.yaw, "pitch": c.pitch, "fov": c.fov })),
        png: png(width, height, rgba),
    })
}
