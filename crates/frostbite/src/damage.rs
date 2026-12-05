//! What wears a car down and how much it takes: a `RaceVehicleDamageGraphConfigData`'s
//! damage by closing speed for each kind of blow ([`Graph`]), and a
//! `RaceVehicleHealthProfileConfigData`'s health ([`health`]); see `docs/FORMATS.md`,
//! "Damage".

use crate::ebx::{Partition, Value};
use crate::level::{elements, field, float, instance_object, vec3};
use crate::progression::ebx;
use crate::store::Store;
use crate::{Result, bail};

/// The damage graph the police cars take blows by.
pub const POLICE_GRAPH: &str = "vehicles/tuning/defaulttuning/policedefaultdamagegraphconfig";
/// Each police car's health profile, by its model (Heat's ebx don't tie the two; read
/// by name): the Charger's, the Corvette's, else the Crown Vic's.
pub const COP_HEALTH: &str = "vehicles/tuning/defaulttuning/cophealthprofile";
pub const CHARGER_HEALTH: &str = "vehicles/tuning/defaulttuning/copdodgechargerhealthprofile";
pub const CORVETTE_HEALTH: &str = "vehicles/tuning/defaulttuning/copcorvettegshealthprofile";

/// The closing speed a graph's x scale is in: km/h (read so: its scales, 110 to 240,
/// are a car's speeds in km/h; decided by Claude, pending review).
pub const KMH_PER_MS: f32 = 3.6;

/// The kind of blow a car takes, each with its own curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blow {
    /// Hit from behind.
    RearEndVictim,
    /// Hitting another from behind.
    RearEndInstigator,
    /// Head-on.
    FrontSmash,
    /// Hit square in the side by another's front.
    TBoneVictim,
    /// Hitting another's side with the front.
    TBoneInstigator,
    /// Side against side.
    SideSlam,
    /// Anything else.
    General,
}

impl Blow {
    const ALL: [Blow; 7] = [
        Blow::RearEndVictim,
        Blow::RearEndInstigator,
        Blow::FrontSmash,
        Blow::TBoneVictim,
        Blow::TBoneInstigator,
        Blow::SideSlam,
        Blow::General,
    ];

    fn field(self) -> &'static str {
        match self {
            Blow::RearEndVictim => "RearEndVictim",
            Blow::RearEndInstigator => "RearEndInstigator",
            Blow::FrontSmash => "FrontSmash",
            Blow::TBoneVictim => "TBoneVictim",
            Blow::TBoneInstigator => "TBoneInstigator",
            Blow::SideSlam => "SideSlam",
            Blow::General => "General",
        }
    }
}

/// One blow's curve: damage by closing speed. `points` are (speed, damage) as
/// fractions of the scales, in order of speed.
#[derive(Debug, Clone, PartialEq)]
pub struct Curve {
    /// The closing speed `points`' 1 stands for, km/h.
    pub speed_scale: f32,
    /// The damage `points`' 1 stands for.
    pub damage_scale: f32,
    pub points: Vec<[f32; 2]>,
}

impl Curve {
    /// The damage a blow closing at `closing` m/s does: straight lines between the
    /// points (the third value of each, a smoothing term, isn't followed), the first
    /// point's below them and the last's above.
    pub fn damage(&self, closing: f32) -> f32 {
        let (Some(first), Some(last)) = (self.points.first(), self.points.last()) else {
            return 0.0;
        };
        if !(closing.is_finite() && self.speed_scale > 0.0) {
            return 0.0;
        }
        let x = closing.abs() * KMH_PER_MS / self.speed_scale;
        let y = if x <= first[0] {
            first[1]
        } else if x >= last[0] {
            last[1]
        } else {
            let k = self.points.partition_point(|p| p[0] <= x).max(1);
            let ([x0, y0], [x1, y1]) = (self.points[k - 1], self.points[k]);
            if x1 > x0 {
                y0 + (y1 - y0) * (x - x0) / (x1 - x0)
            } else {
                y1
            }
        };
        let d = y * self.damage_scale;
        if d.is_finite() { d.max(0.0) } else { 0.0 }
    }
}

/// A damage graph: a curve for each [`Blow`], and how long after a blow another from
/// the same car counts.
#[derive(Debug, Clone, PartialEq)]
pub struct Graph {
    pub curves: Vec<(Blow, Curve)>,
    /// `MinTimeBetweenHitsWithSameEntity`, seconds.
    pub between_hits: f32,
}

impl Graph {
    pub fn read(store: &Store, name: &str) -> Result<Self> {
        let data = ebx(store, name)?;
        parse_graph(&Partition::parse(&data)?)
    }

    /// The damage a `blow` closing at `closing` m/s does (none for a curve not read).
    pub fn damage(&self, blow: Blow, closing: f32) -> f32 {
        (self.curves.iter())
            .find(|(b, _)| *b == blow)
            .map_or(0.0, |(_, c)| c.damage(closing))
    }
}

/// The most points a curve may have: more is read as a broken graph.
const MOST_POINTS: usize = 64;

/// Each curve is a `Vec3` array: a first value not followed, then the speed scale,
/// the damage scale and the number of points, then the points, each a speed and a
/// damage as fractions of the scales and a smoothing term.
fn parse_graph(p: &Partition) -> Result<Graph> {
    let o = instance_object(p, 0)?;
    let mut curves = Vec::new();
    for blow in Blow::ALL {
        let values = elements(p, o, blow.field())?
            .into_iter()
            .map(|v| vec3(p, Some(v)))
            .collect::<Result<Vec<[f32; 3]>>>()?;
        let Some(&[speed_scale, damage_scale, n]) = values.get(1) else {
            bail!("{}: {} is too short", p.name, blow.field());
        };
        let n = n.round();
        let points: Vec<[f32; 2]> = values[2..].iter().map(|v| [v[0], v[1]]).collect();
        let sorted = points.windows(2).all(|w| w[0][0] <= w[1][0] + 0.01);
        if !(n >= 1.0 && n as usize == points.len() && points.len() <= MOST_POINTS)
            || !sorted
            || !(speed_scale > 0.0 && damage_scale >= 0.0)
            || points.iter().flatten().any(|x| !x.is_finite())
        {
            bail!("{}: {} isn't a curve we read", p.name, blow.field());
        }
        curves.push((
            blow,
            Curve {
                speed_scale,
                damage_scale,
                points,
            },
        ));
    }
    let between_hits = float(p, o, "MinTimeBetweenHitsWithSameEntity")?;
    if !(between_hits.is_finite() && between_hits >= 0.0) {
        bail!("{}: {between_hits} s between hits", p.name);
    }
    Ok(Graph {
        curves,
        between_hits,
    })
}

/// A health profile's health: the sizes of its segments added up.
pub fn health(store: &Store, name: &str) -> Result<f32> {
    let data = ebx(store, name)?;
    parse_health(&Partition::parse(&data)?)
}

fn parse_health(p: &Partition) -> Result<f32> {
    let mut total = 0.0;
    for s in elements(p, instance_object(p, 0)?, "Segments")? {
        let Value::Struct(s) = s else {
            bail!("{}: a segment is {s:?}", p.name);
        };
        let size = match field(p, s, "Size")? {
            Some(Value::Float32(x)) => x,
            Some(Value::Int(x)) => x as f32,
            Some(Value::UInt(x)) => x as f32,
            other => bail!("{}: a segment's size is {other:?}", p.name),
        };
        if !(size.is_finite() && size >= 0.0) {
            bail!("{}: a segment's size is {size}", p.name);
        }
        total += size;
    }
    if total <= 0.0 {
        bail!("{}: no health", p.name);
    }
    Ok(total)
}

/// The health profile of the police car `model` (its blueprint's name).
pub fn cop_health_profile(model: &str) -> &'static str {
    let m = model.to_ascii_lowercase();
    if m.contains("charger") {
        CHARGER_HEALTH
    } else if m.contains("corvette") {
        CORVETTE_HEALTH
    } else {
        COP_HEALTH
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The police graph's side slam as the store holds it.
    fn side_slam() -> Curve {
        Curve {
            speed_scale: 110.0,
            damage_scale: 51.0,
            points: vec![
                [0.0, 0.0],
                [0.13333334, 0.0],
                [0.14, 0.29],
                [0.22666664, 0.29411766],
                [0.31833336, 0.29411766],
                [0.5, 0.29411766],
                [0.505, 1.0],
                [1.0, 1.0],
            ],
        }
    }

    #[test]
    fn harder_blows_do_more_damage() {
        let c = side_slam();
        let kmh = |v: f32| v / KMH_PER_MS;
        // Under about 15 km/h, nothing; then about 15; past 55 km/h, all 51.
        assert_eq!(c.damage(kmh(10.0)), 0.0);
        assert!(
            (c.damage(kmh(30.0)) - 15.0).abs() < 0.2,
            "{}",
            c.damage(kmh(30.0))
        );
        assert!((c.damage(kmh(80.0)) - 51.0).abs() < 1e-3);
        assert!((c.damage(kmh(500.0)) - 51.0).abs() < 1e-3);
        // Either way, and nothing for no speed.
        assert_eq!(c.damage(-kmh(80.0)), c.damage(kmh(80.0)));
        assert_eq!(c.damage(f32::NAN), 0.0);
        assert_eq!(c.damage(f32::INFINITY), 0.0);
        // Between points, along the line.
        let mid = c.damage(kmh(0.5025 * 110.0));
        assert!(mid > 15.0 && mid < 51.0, "{mid}");
    }

    #[test]
    fn a_graph_finds_its_blows_curve() {
        let g = Graph {
            curves: vec![(Blow::SideSlam, side_slam())],
            between_hits: 0.7,
        };
        assert!(g.damage(Blow::SideSlam, 30.0) > 50.0);
        assert_eq!(g.damage(Blow::FrontSmash, 30.0), 0.0);
    }

    #[test]
    fn each_cop_car_has_its_profile() {
        assert_eq!(
            cop_health_profile("car_dodge_chargersrt8_2013"),
            CHARGER_HEALTH
        );
        assert_eq!(
            cop_health_profile("car_chevrolet_corvettegscop_2017"),
            CORVETTE_HEALTH
        );
        assert_eq!(
            cop_health_profile("car_ford_crownvictoriapoliceinterceptor_2008"),
            COP_HEALTH
        );
    }

    /// Reads the police graph and the cops' health from the store `NFSH_STORE` points
    /// at, checked by hand against its partitions (2026-12-05).
    #[test]
    fn reads_heats_damage() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let g = Graph::read(&store, POLICE_GRAPH).unwrap();
        assert_eq!(g.between_hits, 0.7);
        assert_eq!(g.curves.len(), 7);
        assert_eq!(g.curves[5], (Blow::SideSlam, side_slam()));
        assert_eq!(health(&store, COP_HEALTH).unwrap(), 35.0);
        assert_eq!(health(&store, CHARGER_HEALTH).unwrap(), 40.0);
        assert_eq!(health(&store, CORVETTE_HEALTH).unwrap(), 40.0);
        assert_eq!(
            health(
                &store,
                "vehicles/tuning/defaulttuning/coprecklesshealthprofile"
            )
            .unwrap(),
            45.0
        );
    }
}
