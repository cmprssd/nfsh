//! `nfsh ui`: one of Heat's screens as a tree, or every widget under a glob read, with
//! what isn't understood counted.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::Path;

use frostbite::ebx::name_hash;
use frostbite::rime::{Axis, Color, Element, FillKind, Kind, Library, NamedValue, Widget};
use frostbite::rime_timeline::{Curve, CurveKind, Keys, SequenceKeys, TransformLayer};
use frostbite::store::Store;
use frostbite::{Error, Location, Result};

/// Fields and events whose ids are printed by name.
const NAMES: [&str; 16] = [
    "Visible",
    "Transform",
    "BlueprintTransform",
    "Alpha",
    "Color",
    "ColorValue",
    "Text",
    "LocalizedText",
    "Texture",
    "Width",
    "Height",
    "MeterValue",
    "Start",
    "Stop",
    "In",
    "Out",
];

/// Prints the widget `name` of the store in `dir`, or reads each one `name`, a glob,
/// matches. The count is the widgets that don't read.
pub fn run(dir: &Path, name: &str) -> Result<(String, u64)> {
    let store = Store::open(dir)?;
    let mut library = Library::new(&store)?;
    if name.contains('*') {
        return survey(&store, &mut library, name);
    }
    let Some(asset) = store.ebx(name) else {
        return Err(Error(format!("no ebx named {name} in the store")));
    };
    let Some(widget) = library.widget(asset.location)? else {
        return Err(Error(format!("{name} is not a widget")));
    };
    let mut out = tree(&widget);
    counts(&mut out, &library);
    Ok((out, 0))
}

fn survey(store: &Store, library: &mut Library, glob: &str) -> Result<(String, u64)> {
    let ebx = (store.superbundles.iter())
        .flat_map(|sb| &sb.bundles)
        .flat_map(|b| &b.bundle.ebx);
    let mut found: BTreeMap<&str, Location> = BTreeMap::new();
    for e in ebx.filter(|e| crate::ebx::matches(glob, &e.name)) {
        found.entry(&e.name).or_insert(e.location);
    }
    let mut out = String::new();
    let mut types: BTreeMap<String, usize> = BTreeMap::new();
    let (mut widgets, mut elements, mut timelines, mut sequences) = (0, 0, 0, 0);
    let mut failed = 0;
    for (name, location) in found {
        match library.widget(location) {
            Ok(None) => {}
            Ok(Some(w)) => {
                widgets += 1;
                elements += w.elements.len();
                timelines += w.timelines.len();
                sequences += w.sequences.len();
                for e in w.elements.into_values() {
                    *types.entry(e.type_name).or_default() += 1;
                }
            }
            Err(e) => {
                failed += 1;
                let _ = writeln!(out, "{name}: {e}");
            }
        }
    }
    let _ = writeln!(
        out,
        "{widgets} widgets read, {failed} not: {elements} elements, {timelines} timelines, \
         {sequences} sequences"
    );
    listed(&mut out, "elements", &types);
    counts(&mut out, library);
    Ok((out, failed))
}

fn counts(out: &mut String, library: &Library) {
    listed(out, "types not understood", &library.unknown);
    listed(out, "assets not in the store, by field", &library.missing);
    if library.unlisted > 0 {
        let _ = writeln!(out, "colours not in their list: {}", library.unlisted);
    }
}

fn listed(out: &mut String, title: &str, counts: &BTreeMap<String, usize>) {
    if counts.is_empty() {
        return;
    }
    let _ = writeln!(out, "{title}:");
    let mut counts: Vec<_> = counts.iter().collect();
    counts.sort_by_key(|&(_, &n)| std::cmp::Reverse(n));
    for (name, n) in counts {
        let _ = writeln!(out, "  {n:5} {name}");
    }
}

/// An id by its name where it is one of [`NAMES`].
fn id(id: i32) -> String {
    let known = NAMES.iter().find(|n| name_hash(n) as i32 == id);
    known.map_or_else(|| id.to_string(), |n| (*n).to_owned())
}

fn tree(w: &Widget) -> String {
    let mut out = format!("{} ({}) {} x {}\n", w.name, w.type_name, w.width, w.height);
    for (index, layer) in &w.layers {
        let hidden = if layer.visible { "" } else { " hidden" };
        let _ = writeln!(out, "layer {index}{hidden}");
        for &e in &layer.elements {
            element(&mut out, w, e, 1, "");
        }
    }
    for (index, t) in &w.timelines {
        let _ = writeln!(
            out,
            "timeline {index}: {} to {} s at {}, {:?}, auto {:?}",
            t.start, t.end, t.rate, t.end_rule, t.auto_play
        );
        for track in &t.tracks {
            let target = match track.element {
                Some(e) => format!("{e}.{}", id(track.field)),
                None => format!("output {}", id(track.pin)),
            };
            let off = if track.disabled { " (disabled)" } else { "" };
            let _ = writeln!(out, "  {target}{off}: {}", keys(&track.keys));
        }
    }
    for (index, s) in &w.sequences {
        let _ = writeln!(
            out,
            "sequence {index}: {} s at {}, looping {}, auto {}",
            s.length, s.speed, s.looping, s.auto_start
        );
        for track in &s.tracks {
            let keys = match &track.keys {
                SequenceKeys::Float(how, keys) => format!("{how:?} {keys:?}"),
                SequenceKeys::Part(part, keys) => format!("{part:?}, {} keys", keys.len()),
            };
            let _ = writeln!(out, "  output {}: {keys}", id(track.pin));
        }
    }
    for (index, values) in &w.values {
        let _ = writeln!(out, "values {index}:");
        for v in values {
            let value = match &v.value {
                NamedValue::Float(x) => x.to_string(),
                NamedValue::Color(c) => format!("{:?}", c.default),
                NamedValue::Texture(t) => t.as_ref().map_or("none", |t| &t.name).to_owned(),
                NamedValue::Font(f) => f.as_ref().map_or("none", |f| &f.name).to_owned(),
            };
            let _ = writeln!(out, "  {} = {value}", v.name);
        }
    }
    for (index, entity) in &w.entities {
        let unread = if entity.logic.is_none() {
            ", not run"
        } else {
            ""
        };
        let _ = writeln!(out, "entity {index}: {}{unread}", entity.type_name);
    }
    if let Some(i) = &w.interface {
        let _ = writeln!(
            out,
            "interface {}: {} events in, {} out, {} links in, {} out",
            i.instance,
            i.events_in.len(),
            i.events_out.len(),
            i.links_in.len(),
            i.links_out.len()
        );
        for (field, default) in &i.fields {
            let default = default.as_ref().map_or("none".into(), |d| format!("{d:?}"));
            let _ = writeln!(out, "  {}: {default}", id(*field));
        }
    }
    let ends = [
        ("property", &w.properties),
        ("link", &w.links),
        ("event", &w.events),
    ];
    for (what, connections) in ends {
        for c in connections {
            let end = |i: Option<usize>| i.map_or("none".into(), |i| i.to_string());
            let _ = writeln!(
                out,
                "{what} {}.{} -> {}.{}",
                end(c.source),
                id(c.source_id),
                end(c.target),
                id(c.target_id)
            );
        }
    }
    out
}

fn element(out: &mut String, w: &Widget, index: usize, depth: usize, role: &str) {
    let Some(e) = w.elements.get(&index) else {
        return;
    };
    let _ = write!(out, "{:1$}", "", 2 * depth);
    let _ = writeln!(out, "{role}{index} {}", line(e));
    if let Kind::Mask { masks, .. } = &e.kind {
        for &m in masks {
            element(out, w, m, depth + 1, "mask ");
        }
    }
    for &c in &e.children {
        element(out, w, c, depth + 1, "");
    }
}

fn line(e: &Element) -> String {
    let ty = e.type_name.trim_end_matches("ElementData");
    let ty = ty.trim_start_matches("Rime");
    let mut out = format!("{ty} {:?}", e.name.as_deref().unwrap_or(""));
    let _ = write!(
        out,
        " {} x {}, x {}, y {}",
        e.width,
        e.height,
        axis(&e.horizontal),
        axis(&e.vertical)
    );
    let trans = e.transform.trans;
    if trans != [0.0; 3] {
        let _ = write!(out, ", moved {trans:?}");
    }
    if !e.visible {
        out.push_str(", hidden");
    }
    if e.alpha != 1.0 {
        let _ = write!(out, ", alpha {}", e.alpha);
    }
    if e.color.name.is_some() || e.color.values.default != [1.0; 3] {
        let _ = write!(out, ", {}", color(&e.color));
    }
    let blend = format!("{:?}", e.blend);
    if blend != "Normal" {
        let _ = write!(out, ", {blend}");
    }
    let name = |a: &Option<frostbite::rime::AssetRef>| match a {
        Some(a) => a.name.clone(),
        None => "none".to_owned(),
    };
    let _ = match &e.kind {
        Kind::Container(_) | Kind::Unknown => Ok(()),
        Kind::Fill(None) => write!(out, ": solid"),
        Kind::Fill(Some(style)) => {
            let layers = style.layers.iter().map(|l| {
                let kind = match &l.kind {
                    FillKind::Solid => "solid".to_owned(),
                    FillKind::Outline { thickness, .. } => format!("outline {thickness}"),
                    FillKind::Texture(t) => name(t),
                };
                format!("{kind} alpha {} {}", l.alpha, color(&l.color))
            });
            let layers: Vec<String> = layers.collect();
            write!(out, ": {} [{}]", style.name, layers.join("; "))
        }
        Kind::Texture {
            texture, resize, ..
        } => write!(out, ": {} {resize:?}", name(texture)),
        Kind::Text(t) => {
            let font = t.font.as_ref();
            write!(
                out,
                ": {:?} in {} {}, {:?} {:?} {:?}{}",
                t.id.as_ref().or(t.text.as_ref()).map_or("", |s| s),
                font.map_or("no font", |f| &f.name),
                font.map_or(0.0, |f| f.size),
                t.align.0,
                t.align.1,
                t.fit,
                t.effect
                    .as_ref()
                    .map_or(String::new(), |e| format!(", {}", e.name))
            )
        }
        Kind::Widget {
            blueprint,
            on_event,
            ..
        } => {
            let when = if *on_event { ", on event" } else { "" };
            write!(out, ": {}{when}", name(blueprint))
        }
        Kind::Meter { texture, .. } => write!(out, ": {}", name(texture)),
        kind => write!(out, ": {kind:?}"),
    };
    out
}

/// An axis as its start and end: the anchor and the offset from it.
fn axis(a: &Axis) -> String {
    format!(
        "{}{:+}..{}{:+}",
        a.anchor_start, a.offset_start, a.anchor_end, a.offset_end
    )
}

fn color(c: &Color) -> String {
    let [r, g, b] = c.values.default;
    match &c.name {
        Some(name) => format!("{name} ({r}, {g}, {b})"),
        None => format!("({r}, {g}, {b})"),
    }
}

fn curve(c: &Curve) -> String {
    let keys: Vec<(f32, f32)> = c.keys.iter().map(|k| (k.time, k.value)).collect();
    format!("{:?} {keys:?}", c.kind)
}

fn keys(keys: &Keys) -> String {
    match keys {
        Keys::Bool(k) => format!("{k:?}"),
        Keys::Int(k) => format!("{k:?}"),
        Keys::Event { times, .. } => format!("events at {times:?}"),
        Keys::Color { keys, .. } => format!("{keys:?}"),
        Keys::Float(c) => curve(c),
        Keys::Vec3(_) => "three curves".to_owned(),
        Keys::Transform(layers) => {
            let layer = |l: &TransformLayer| {
                let mut out = format!("{:?} {:#x}", l.blend, l.components);
                let parts = [
                    ("moved", &l.translation),
                    ("turned", &l.rotation),
                    ("scaled", &l.scale),
                ];
                for (what, tracks) in parts {
                    for (axis, track) in ["x", "y", "z"].iter().zip(tracks) {
                        if let Some(t) = track.as_ref().filter(|t| t.curve.kind != CurveKind::Zero)
                        {
                            let _ = write!(out, " {what} {axis} {}", curve(&t.curve));
                        }
                    }
                }
                out
            };
            let layers: Vec<String> = layers.iter().map(layer).collect();
            format!("transform [{}]", layers.join(", "))
        }
    }
}
