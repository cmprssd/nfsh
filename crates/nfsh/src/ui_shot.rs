//! `nfsh ui STORE NAME SECONDS PNG`: one of Heat's screens ([`Screen`]) drawn without a
//! window. Every circular meter is 0 in the files, so one value may be given for them all.

use std::path::Path;

use frostbite::rime::{Kind, Widget};
use frostbite::rime_logic::Data;
use frostbite::store::Store;
use frostbite::{Error, Result};
use nfsh_render::rime_layout::SCREEN;
use nfsh_render::{Gpu, Rime, Target};

use crate::screens::{Kit, Loaded};
use crate::view::write_png;

pub fn run(
    dir: &Path,
    name: &str,
    seconds: f32,
    meters: Option<f32>,
    given: &[(String, Data)],
    png: &Path,
) -> Result<String> {
    let store = Store::open(dir)?;
    let gpu = Gpu::new_headless().map_err(failed)?;
    let Loaded {
        mut kit,
        screens: [mut screen],
        images,
        failures,
    } = Kit::load(&gpu, &store, [name])?;
    let mut out: String = failures.iter().map(|f| format!("{f}\n")).collect();
    let mut events = false;
    for (name, value) in given {
        if let Some((channel, field)) = name.split_once('.') {
            screen.send(channel, field, value.clone());
            events = true;
            continue;
        }
        match value {
            Data::Int(n) if name == "participants" => screen.participants = *n.max(&0) as usize,
            _ => screen.give(name, value.clone()),
        }
        screen.hold(name, value.clone());
    }
    if events {
        // What a channel feeds goes by events: as in the game, a frame at a time.
        screen.step(0.0, &kit);
        for _ in 0..(seconds.clamp(0.0, 60.0) * 60.0) as usize {
            screen.step(1.0 / 60.0, &kit);
        }
    } else {
        screen.pose(seconds, &kit);
    }
    if let Some(to) = meters {
        set_meters(&mut screen.widget, to);
    }
    let drawing = kit.layout(&[&screen], SCREEN);
    let mut rime = Rime::new(&gpu, Target::COLOR_FORMAT, images).map_err(failed)?;
    let size = (SCREEN[0] as u32, SCREEN[1] as u32);
    let mut target = Target::new(&gpu, size.0, size.1).map_err(failed)?;
    let extent = target.color.extent;
    let mut recorded = Ok(());
    let pixels = target
        .render(|cmd| recorded = rime.record(cmd, extent, &drawing))
        .map_err(failed)?;
    recorded.map_err(failed)?;
    write_png(png, size, &pixels).map_err(Error)?;
    out.push_str(&format!(
        "{} written: {} quads through {} masks, from {} textures and {} widgets\n",
        png.display(),
        drawing.quads.len(),
        drawing.masks.len(),
        kit.assets.textures.len(),
        count(&screen.widget)
    ));
    Ok(out)
}

/// A `FIELD=VALUE` argument: a number with a point or without, `true`, `false` or a text.
pub fn given(argument: &str) -> Option<(String, Data)> {
    let (name, value) = argument.split_once('=')?;
    Some((name.to_owned(), Data::parse(value)))
}

fn failed(e: nfsh_render::Error) -> Error {
    Error(e.0)
}

fn set_meters(widget: &mut Widget, to: f32) {
    for e in widget.elements.values_mut() {
        if let Kind::Meter { value, .. } = &mut e.kind {
            *value = to;
        }
    }
    for inner in widget.inner.values_mut() {
        set_meters(inner, to);
    }
}

/// How many widgets `widget` is, with those in it.
fn count(widget: &Widget) -> usize {
    1 + widget.inner.values().map(count).sum::<usize>()
}
