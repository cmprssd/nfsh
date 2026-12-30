//! `nfsh ui STORE NAME SECONDS PNG`: one of Heat's screens drawn without a window. Its
//! logic doesn't run: every timeline of the screen itself is taken as started together, and
//! the widgets in it show as their files have them, their own looping parts playing. Every
//! circular meter is 0 there, so one value may be given for them all. Its texts are in
//! English.

use std::collections::BTreeSet;
use std::path::Path;

use frostbite::rime::{AssetRef, FillKind, Kind, Library, Widget};
use frostbite::rime_timeline::AutoPlay;
use frostbite::store::Store;
use frostbite::text::{ENGLISH, Text};
use frostbite::texture::Textures;
use frostbite::{Error, Result, font};
use nfsh_render::rime::is_white;
use nfsh_render::rime_layout::{Assets, SCREEN, layout};
use nfsh_render::rime_text::Fonts;
use nfsh_render::zone::{mips, sampled_format};
use nfsh_render::{Gpu, Image, Rime, Target};

use crate::view::write_png;

pub fn run(
    dir: &Path,
    name: &str,
    seconds: f32,
    meters: Option<f32>,
    png: &Path,
) -> Result<String> {
    let store = Store::open(dir)?;
    let mut library = Library::new(&store)?;
    let mut screen = read(&store, &mut library, name)?;
    pose(&mut screen, seconds, |_| true);
    set_meters(&mut screen, meters);

    let mut fonts = Fonts::new(Some(Text::read(&store, ENGLISH)?));
    let mut failures = fonts.add(&screen, |name| font::ttf(&store, name));
    let mut assets = Assets::default();
    let (mut wanted, mut pictures) = (Vec::new(), BTreeSet::new());
    named(&screen, &mut wanted, &mut pictures);
    while let Some(asset) = wanted.pop() {
        if assets.widgets.contains_key(&asset.partition) {
            continue;
        }
        let mut widget = read(&store, &mut library, &asset.name)?;
        pose(&mut widget, seconds, |auto| auto == AutoPlay::Play);
        set_meters(&mut widget, meters);
        named(&widget, &mut wanted, &mut pictures);
        failures.extend(fonts.add(&widget, |name| font::ttf(&store, name)));
        assets.widgets.insert(asset.partition, widget);
    }

    let gpu = Gpu::new_headless().map_err(failed)?;
    let mut textures = Textures::new(&store)?;
    let mut images = Vec::new();
    let mut out: String = failures.iter().map(|f| format!("{f}\n")).collect();
    for partition in pictures {
        let (name, texture) = textures.by_partition(&partition)?;
        let size = [f32::from(texture.width), f32::from(texture.height)];
        let (texture, data) = textures.pixels(&texture)?;
        let image = sampled_format(&gpu, &texture).and_then(|format| {
            let mips = mips(&texture, data.len())?;
            let image = Image::sampled(&gpu, format, &mips, &data).map_err(|e| e.0)?;
            Ok((image, is_white(format, &data)))
        });
        match image {
            Ok((image, white)) => {
                if white {
                    assets.white.insert(partition);
                }
                assets.textures.insert(partition, size);
                images.push((partition, image));
            }
            Err(why) => out.push_str(&format!("{name} not drawn: {why}\n")),
        }
    }
    let drawing = layout(&screen, &assets, &mut fonts, SCREEN);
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
        assets.textures.len(),
        assets.widgets.len() + 1
    ));
    Ok(out)
}

fn failed(e: nfsh_render::Error) -> Error {
    Error(e.0)
}

fn read(store: &Store, library: &mut Library, name: &str) -> Result<Widget> {
    let Some(asset) = store.ebx(name) else {
        return Err(Error(format!("no ebx named {name} in the store")));
    };
    let widget = library.widget(asset.location)?;
    widget.ok_or_else(|| Error(format!("{name} is not a widget")))
}

/// The timelines `plays` picks, `seconds` after they started.
fn pose(widget: &mut Widget, seconds: f32, plays: impl Fn(AutoPlay) -> bool) {
    let picked = widget.timelines.iter().filter(|(_, t)| plays(t.auto_play));
    let times: Vec<(usize, f32)> = picked.map(|(&i, t)| (i, t.time(seconds))).collect();
    for (timeline, time) in times {
        widget.pose(timeline, time);
    }
}

fn set_meters(widget: &mut Widget, to: Option<f32>) {
    for e in widget.elements.values_mut() {
        if let (Kind::Meter { value, .. }, Some(to)) = (&mut e.kind, to) {
            *value = to;
        }
    }
}

/// The widgets and textures `widget`'s elements name.
fn named(widget: &Widget, widgets: &mut Vec<AssetRef>, textures: &mut BTreeSet<[u8; 16]>) {
    for e in widget.elements.values() {
        match &e.kind {
            Kind::Widget {
                blueprint: Some(b), ..
            } => widgets.push(b.clone()),
            Kind::Texture {
                texture: Some(t), ..
            }
            | Kind::Meter {
                texture: Some(t), ..
            } => {
                textures.insert(t.partition);
            }
            Kind::Fill(Some(style)) => {
                for layer in &style.layers {
                    if let FillKind::Texture(Some(t)) = &layer.kind {
                        textures.insert(t.partition);
                    }
                }
            }
            _ => {}
        }
    }
}
