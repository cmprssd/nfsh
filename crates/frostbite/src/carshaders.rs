//! What the cars' materials leave to their shaders (`vehicles/shaders/...`): most of
//! a car's materials name few parameters or none (the paint, the chassis, the trim),
//! the rest being their shader's defaults in the cars' shader database
//! ([`crate::shaderdb::VEHICLES`]): its constants (`Ext_Carpaint_Diffuse`,
//! `Ext_Caliper_Diffuse`, `C_ClearGlass`, ...) and the textures it binds itself
//! (`shared_car_chassis_d`, `swatches_d`). See docs/FORMATS.md, "Car materials".

use std::collections::{BTreeSet, HashMap};

use crate::Result;
use crate::ebx::{Partition, name_hash};
use crate::shaderdb::{ShaderDb, texture_names};
use crate::store::Store;
use crate::texture::{Material, TextureParameter};

/// The cars' shaders' defaults, and the partitions of the textures they bind as they
/// are found.
#[derive(Debug)]
pub struct Shaders {
    db: ShaderDb,
    /// Each bound texture's ebx name, by its name hash.
    names: HashMap<u32, String>,
    /// Each bound texture's partition, once looked for; `None` when the store lacks it.
    partitions: HashMap<u32, Option<[u8; 16]>>,
}

impl Shaders {
    pub fn read(store: &Store) -> Result<Self> {
        Ok(Self::new(ShaderDb::read_vehicles(store)?, store))
    }

    fn new(db: ShaderDb, store: &Store) -> Self {
        let wanted: BTreeSet<u32> = db.blocks.iter().flatten().map(|b| b.texture).collect();
        Self {
            names: texture_names(store, &wanted),
            db,
            partitions: HashMap::new(),
        }
    }

    /// `m`, of the shader named `shader`, with what it leaves to the shader: each
    /// constant it doesn't set, at the shader's default, and each texture the shader
    /// binds itself, as a parameter named as the texture is (its name's last part,
    /// e.g. `shared_car_chassis_d`), from the parameter block naming the most of
    /// either, then what the car itself sets ([`Look`]); `find` gives a texture's partition by its ebx name ([`partition`]),
    /// asked once per texture. A paint shader's `Ext_Carpaint_Diffuse` is `paint`
    /// when given (the game sets it from the car's paint), and its
    /// [`LIVERY`] the colour map `livery` when given (else its own, `default_black`:
    /// none). A window's (`cs_pbr_glass…`) `Ext_WindowTint`, how much light it lets
    /// through, is `window_tint` when given (the car's, [`crate::vehicle::window_tint`]).
    pub fn fill(
        &mut self,
        m: &mut Material,
        shader: &str,
        look: &Look,
        mut find: impl FnMut(&str) -> Option<[u8; 16]>,
    ) {
        if let Some(block) = self.db.fullest_block(name_hash(&shader.to_lowercase())) {
            for c in &self.db.constants[block] {
                if m.vector(&c.name).is_none() {
                    m.vectors.push((c.name.clone(), c.default));
                }
            }
            for b in self.db.blocks[block].clone() {
                let Some(name) = self.names.get(&b.texture) else {
                    continue;
                };
                let short = name.rsplit('/').next().unwrap_or(name).to_lowercase();
                if m.textures.iter().any(|t| t.name == short) {
                    continue;
                }
                let texture = *self
                    .partitions
                    .entry(b.texture)
                    .or_insert_with(|| find(name));
                m.textures.push(TextureParameter {
                    name: short,
                    texture,
                });
            }
        }
        let Look {
            paint,
            material,
            livery,
            window_tint,
        } = *look;
        let lower = shader.to_lowercase();
        if let Some(t) = window_tint.filter(|_| lower.contains("/cs_pbr_glass")) {
            m.vectors.retain(|v| v.0 != WINDOW_TINT);
            m.vectors.push((WINDOW_TINT.into(), [t; 4]));
        }
        if !lower.contains("carpaint") {
            return;
        }
        if let Some([r, g, b]) = paint {
            m.vectors.retain(|v| v.0 != "Ext_Carpaint_Diffuse");
            m.vectors
                .push(("Ext_Carpaint_Diffuse".into(), [r, g, b, 1.0]));
        }
        if let Some([x, y, z]) = material {
            m.vectors.retain(|v| v.0 != PAINT_MATERIAL);
            m.vectors.push((PAINT_MATERIAL.into(), [x, y, z, 0.0]));
        }
        if let Some(texture) = livery {
            m.textures.retain(|t| t.name != LIVERY);
            m.textures.push(TextureParameter {
                name: LIVERY.into(),
                texture: Some(texture),
            });
        }
    }
}

/// What a car sets on its materials over their shaders' defaults; `None` leaves the
/// shader's own.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Look {
    /// The paint's colour (`Ext_Carpaint_Diffuse`).
    pub paint: Option<[f32; 3]>,
    /// The paint's type ([`PAINT_MATERIAL`]).
    pub material: Option<[f32; 3]>,
    /// The livery's colour map's partition ([`LIVERY`]).
    pub livery: Option<[u8; 16]>,
    /// The windows' tint ([`WINDOW_TINT`]).
    pub window_tint: Option<f32>,
}

/// The paint's type, as its shader names it: the car item's `Material` (the shader's
/// default, (0.7, 0.4, 0.3), is never left on a car with an item).
pub const PAINT_MATERIAL: &str = "Ext_Carpaint_Material";

/// The paint's livery colour map, as its material names it: the livery's colour, its
/// alpha how much of it covers the paint (`default_black`, transparent, for none).
pub const LIVERY: &str = "Ext_T_Livery_Diffuse";

/// How much light a window lets through (its glass shader's constant; 1 by default).
pub const WINDOW_TINT: &str = "Ext_WindowTint";

/// The partition of the ebx named `name`, if the store holds it.
pub fn partition(store: &Store, name: &str) -> Option<[u8; 16]> {
    let asset = store.ebx(name)?;
    let data = store.entries().ok()?.read(asset.location).ok()?;
    Some(Partition::parse(&data).ok()?.header.guid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shaderdb::{Binding, Constant, Permutation};

    fn shaders(constants: Vec<Constant>, blocks: Vec<Vec<Binding>>) -> Shaders {
        let hash = name_hash("vehicles/shaders/cs_pbr_carpaint_max");
        let n = blocks.len() as u32;
        let db = ShaderDb {
            constants: (0..n)
                .map(|i| {
                    if i == 1 {
                        constants.clone()
                    } else {
                        Vec::new()
                    }
                })
                .collect(),
            blocks,
            programs: vec![[0; 16]],
            vertex_programs: Vec::new(),
            permutations: (0..n)
                .map(|block| Permutation {
                    shader: hash,
                    block,
                    program: 0,
                    vertex_program: None,
                })
                .collect(),
        };
        Shaders {
            db,
            names: HashMap::from([(7, "vehicles/commontextures/constants/Swatches_D".into())]),
            partitions: HashMap::from([(7, Some([7; 16]))]),
        }
    }

    #[test]
    fn a_material_takes_its_shaders_defaults_and_textures_and_the_cars_paint() {
        let constant = |name: &str, default| Constant {
            name: name.into(),
            register: 0,
            default,
        };
        // The depth-only block (none) is passed over for the one naming the most.
        let mut s = shaders(
            vec![
                constant("Ext_Carpaint_Diffuse", [0.5; 4]),
                constant("SwatchNum", [256.0, 0.0, 0.0, 0.0]),
            ],
            vec![
                vec![],
                vec![Binding {
                    texture: 7,
                    slot: 2,
                }],
            ],
        );
        let none = |_: &str| -> Option<[u8; 16]> { panic!("already found") };
        let mut m = Material {
            vectors: vec![("SwatchNum".into(), [16.0, 0.0, 0.0, 0.0])],
            ..Material::default()
        };
        let mut plain = m.clone();
        s.fill(
            &mut plain,
            "Vehicles/Shaders/CS_PBR_Carpaint_Max",
            &Look::default(),
            none,
        );
        assert_eq!(plain.vector("Ext_Carpaint_Diffuse"), Some([0.5; 4]));
        assert_eq!(
            plain.vector("SwatchNum"),
            Some([16.0, 0.0, 0.0, 0.0]),
            "its own"
        );
        assert_eq!(plain.texture("swatches_d"), Some([7; 16]));
        s.fill(
            &mut m,
            "vehicles/shaders/cs_pbr_carpaint_max",
            &Look {
                paint: Some([0.443, 0.086, 0.01]),
                material: Some([0.19, 0.0, 0.0]),
                livery: Some([9; 16]),
                window_tint: Some(0.9),
            },
            none,
        );
        assert_eq!(m.vector(WINDOW_TINT), None, "not a window");
        assert_eq!(
            m.vector("Ext_Carpaint_Diffuse"),
            Some([0.443, 0.086, 0.01, 1.0])
        );
        assert_eq!(m.texture(LIVERY), Some([9; 16]), "the livery given");
        assert_eq!(m.vector(PAINT_MATERIAL), Some([0.19, 0.0, 0.0, 0.0]));
        assert_eq!(plain.vector(PAINT_MATERIAL), None, "none given");
        assert_eq!(plain.texture(LIVERY), None);
        let mut other = Material::default();
        s.fill(
            &mut other,
            "vehicles/shaders/cs_pbr_glass_max",
            &Look {
                paint: Some([1.0; 3]),
                material: Some([0.19, 0.0, 0.0]),
                livery: Some([9; 16]),
                window_tint: None,
            },
            none,
        );
        assert_eq!(other, Material::default(), "no block, no paint");
        s.fill(
            &mut other,
            "vehicles/shaders/cs_pbr_glass_max",
            &Look {
                window_tint: Some(0.9),
                ..Look::default()
            },
            none,
        );
        assert_eq!(other.vector(WINDOW_TINT), Some([0.9; 4]), "the car's tint");
    }

    /// The GT-R from the store `NFSH_STORE` points at: the cars' shader database
    /// reads whole, and the car's paint, chassis and trim take their shaders' own.
    #[test]
    fn the_gtrs_materials_take_their_shaders_paint_chassis_and_swatches() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let db = ShaderDb::read_vehicles(&store).unwrap();
        let sizes = (db.blocks.len(), db.programs.len(), db.permutations.len());
        assert_eq!(sizes, (707, 782, 10228));
        let car = crate::vehicle::read(&store, crate::vehicle::DEFAULT_CAR).unwrap();
        assert_eq!(car.paint, Some([0.443, 0.086, 0.01]));
        assert_eq!(car.paint_material, Some([0.19, 0.0, 0.0]));
        let mut shaders = Shaders::new(db, &store);
        let asset = store.ebx(&car.mesh.name).unwrap();
        let data = store.entries().unwrap().read(asset.location).unwrap();
        let mut materials = crate::texture::materials(&Partition::parse(&data).unwrap()).unwrap();
        let mut by_shader = HashMap::new();
        for m in &mut materials {
            let shader = store
                .partition_name(&m.shader.unwrap())
                .unwrap()
                .to_lowercase();
            shaders.fill(
                m,
                &shader,
                &Look {
                    paint: car.paint,
                    material: car.paint_material,
                    livery: None,
                    window_tint: car.window_tint,
                },
                |name| partition(&store, name),
            );
            by_shader.insert(shader, m.clone());
        }
        let m = |name: &str| &by_shader[&format!("vehicles/shaders/{name}")];
        let paint = m("cs_pbr_carpaint_max");
        assert_eq!(
            paint.vector("Ext_Carpaint_Diffuse"),
            Some([0.443, 0.086, 0.01, 1.0])
        );
        assert_eq!(paint.vector("SwatchNum"), Some([256.0, 0.0, 0.0, 0.0]));
        assert!(paint.texture(LIVERY).is_some(), "its own, default_black");
        assert!(
            paint.texture("trimswatches_da").is_some(),
            "its trim's swatches"
        );
        assert!(
            m("cs_pbr_chassis_max")
                .texture("shared_car_chassis_d")
                .is_some()
        );
        assert!(m("cs_pbr_opaque_max").texture("swatches_d").is_some());
        assert_eq!(car.window_tint, Some(0.9), "its item's");
        assert_eq!(
            m("cs_pbr_glass_max").vector(WINDOW_TINT),
            Some([0.9; 4]),
            "the car's, over the shader's 1"
        );
    }
}
