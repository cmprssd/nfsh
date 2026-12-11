//! The cars on Heat's streets, parked and driving: its ten traffic cars, each model read
//! once and every car of it drawn from the same meshes, in its own paint
//! (`docs/DECISIONS.md`, "Cars of one model share their meshes").

use std::collections::HashMap;
use std::sync::Arc;

use frostbite::carshaders::Shaders;
use frostbite::mesh::Meshes;
use frostbite::parked::{self, Paint};
use frostbite::store::Store;
use frostbite::vehicle;
use nfsh_render::scene::Scene;

use crate::drive::{Driving, Fitted, Surface};

/// Places the streets' cars in one scene.
pub struct Fleet<'a> {
    pub store: &'a Store,
    meshes: Meshes<'a>,
    /// None read, the cars are drawn as their materials name them alone.
    shaders: Option<Shaders>,
    /// The models asked for so far, by name; none for one that can't be drawn.
    models: HashMap<&'static str, Option<Model>>,
}

struct Model {
    /// The first car placed, whose meshes the others are drawn from.
    first: Fitted,
    /// Its own paint, for want of a palette's.
    paint: Option<[f32; 3]>,
    palette: Vec<Paint>,
}

impl<'a> Fleet<'a> {
    pub fn read(store: &'a Store) -> Result<Self, String> {
        Ok(Self {
            store,
            meshes: Meshes::new(store).map_err(|e| e.to_string())?,
            shaders: Shaders::read(store)
                .inspect_err(|e| eprintln!("  street cars: no car shaders ({e})"))
                .ok(),
            models: HashMap::new(),
        })
    }

    /// Adds a `name`, painted from its palette by `id`, to `scene` (always the same one),
    /// standing at `start` on `surface`; `None` when it can't be drawn (said on stderr once).
    pub fn add(
        &mut self,
        scene: &mut Scene,
        name: &'static str,
        id: &[u8; 16],
        surface: &Arc<Surface>,
        start: [f32; 3],
        heading: f32,
    ) -> Option<Driving> {
        let fitted = match self.models.get(name) {
            Some(model) => {
                let m = model.as_ref()?;
                let paint = parked::paint_of(id, &m.palette).or(m.paint);
                m.first.again(scene, paint)?
            }
            None => {
                let model = (self.first(scene, name, id))
                    .inspect_err(|e| eprintln!("  street cars: {name} not drawn ({e})"))
                    .ok();
                let fitted = model.as_ref().map(|m| m.first.clone());
                self.models.insert(name, model);
                fitted?
            }
        };
        let surface = surface.clone();
        Some(Driving::standing(scene, fitted, surface, start, heading))
    }

    /// Reads the model `name` and adds its first car to `scene`, painted by `id`.
    fn first(&mut self, scene: &mut Scene, name: &str, id: &[u8; 16]) -> Result<Model, String> {
        let mut car = vehicle::read(self.store, name).map_err(|e| e.to_string())?;
        let palette = parked::palette(self.store, name).unwrap_or_else(|e| {
            eprintln!("  street cars: {name} keeps its own paint ({e})");
            Vec::new()
        });
        let paint = car.paint;
        car.paint = parked::paint_of(id, &palette).or(paint);
        Ok(Model {
            first: Fitted::new(&mut self.meshes, self.shaders.as_mut(), scene, &car)?,
            paint,
            palette,
        })
    }
}
