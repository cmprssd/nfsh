//! What moves a car along: its engine, gearbox, brakes, tyres' grip and drag, read
//! from its tuning partitions (`vehicles/tuning/<car>/<car>_<system>config`).
//!
//! Heat's tuning is in mixed units, settled from the data (DECISIONS "2026-12-04: The
//! driven car's powertrain"): torque in lb-ft (a 2000 Civic Type R's peak is 118, a
//! McLaren F1's 479.5, their makers' figures in lb-ft), speeds in mph (every car's
//! `TopSpeed` is the same 230, a ceiling, the Regera's 255 its claimed 410 km/h), the
//! rest metric. Curves are cubic splines: see [`Curve`].

use crate::ebx::{Partition, Value};
use crate::level::{elements, field, float, vec3};
use crate::parts::Induction;
use crate::tyre::Tyre;
use crate::{Result, bail};

/// Newton-metres in a pound-foot.
pub const LB_FT: f32 = 1.355_818;
/// Metres per second in a mile per hour.
pub const MPH: f32 = 0.447_04;
/// The most points a [`Curve`] holds; Heat's have 8.
pub const CURVE_POINTS: usize = 16;
/// The most forward gears a [`Powertrain`] holds; Heat's cars have 1 to 8.
pub const MAX_GEARS: usize = 8;

/// A tuning curve: Heat's `Vec3[]` of a header and its points. Element 0 is the
/// lower corner (x, y, and z = 1, the spline kind), element 1 the upper (x, y, and
/// z = the number of points); each point is then x and y from 0 to 1 within those
/// corners and z the spline's second derivative there, in those 0..1 units (they
/// satisfy the cubic spline's continuity equations, checked on the GT-R's torque).
/// Outside its first and last points the curve holds their values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Curve {
    x: [f32; 2],
    y: [f32; 2],
    len: usize,
    points: [[f32; 3]; CURVE_POINTS],
}

impl Curve {
    /// The curve of a `Vec3[]`'s elements.
    pub fn new(elements: &[[f32; 3]]) -> Result<Self> {
        let [lo, hi, rest @ ..] = elements else {
            bail!("a curve of {} elements", elements.len());
        };
        let len = (hi[2].max(0.0) as usize).min(rest.len());
        if len == 0 || len > CURVE_POINTS {
            bail!("a curve of {len} points");
        }
        if elements.iter().flatten().any(|v| !v.is_finite()) {
            bail!("a curve with a value that isn't a number");
        }
        let mut points = [[0.0; 3]; CURVE_POINTS];
        points[..len].copy_from_slice(&rest[..len]);
        if points[..len].windows(2).any(|w| w[1][0] < w[0][0]) {
            bail!("a curve whose points go back");
        }
        Ok(Self {
            x: [lo[0], hi[0]],
            y: [lo[1], hi[1]],
            len,
            points,
        })
    }

    /// Its value at `x`.
    pub fn at(&self, x: f32) -> f32 {
        let span = self.x[1] - self.x[0];
        let u = if span != 0.0 {
            (x - self.x[0]) / span
        } else {
            0.0
        };
        self.y[0] + spline(&self.points[..self.len], u) * (self.y[1] - self.y[0])
    }

    /// It with every value `k` times as high.
    pub fn scaled(mut self, k: f32) -> Self {
        self.y = self.y.map(|y| y * k);
        self
    }

    /// Its highest value over its points (not between them).
    pub fn peak(&self) -> f32 {
        let at = |p: &[f32; 3]| self.y[0] + p[1] * (self.y[1] - self.y[0]);
        self.points[..self.len]
            .iter()
            .map(at)
            .fold(f32::NEG_INFINITY, f32::max)
    }
}

/// The cubic spline through `points` (x, y, second derivative) at `u`.
fn spline(points: &[[f32; 3]], u: f32) -> f32 {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return 0.0;
    };
    if u.is_nan() || u <= first[0] {
        return first[1];
    }
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        if u > b[0] {
            continue;
        }
        let h = b[0] - a[0];
        if h <= 0.0 {
            return b[1];
        }
        let (t, s) = ((b[0] - u) / h, (u - a[0]) / h);
        return t * a[1]
            + s * b[1]
            + ((t * t * t - t) * a[2] + (s * s * s - s) * b[2]) * h * h / 6.0;
    }
    last[1]
}

/// One gear: its ratio, the share of torque it passes (a scale, above 1 in some of
/// Heat's tunings), and the engine speeds at
/// which the automatic gearbox leaves it for the next gear up or down.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Gear {
    pub ratio: f32,
    pub efficiency: f32,
    pub up_rpm: f32,
    pub down_rpm: f32,
}

/// The tuning partitions a [`Powertrain`] is read from, each read at its first
/// instance.
pub struct Tuning<'a> {
    pub chassis: &'a Partition<'a>,
    pub aero: &'a Partition<'a>,
    pub engine: &'a Partition<'a>,
    pub transmission: &'a Partition<'a>,
    pub brakes: &'a Partition<'a>,
    /// `<car>_tireconfig`: the tyres' sizes.
    pub tire: &'a Partition<'a>,
    /// `<car>_analyticaltireconfigfront` and `…rear`: their grip.
    pub tire_front: &'a Partition<'a>,
    pub tire_rear: &'a Partition<'a>,
}

/// What drives a car along.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Powertrain {
    /// `Torque`: the engine's full-throttle torque, lb-ft, by rpm.
    pub torque: Curve,
    /// What its parts add to that at any rpm, lb-ft: none in its own tuning.
    pub added: f32,
    /// Its forced induction's boost over both: none in its own tuning.
    pub induction: Induction,
    /// `EngineFrictionTorque`: its drag off the throttle, lb-ft (negative), by rpm.
    pub friction: Curve,
    /// `EngineBrakingVsGear`: how much of that drag reaches the wheels, by gear.
    pub engine_braking: Curve,
    /// `Idle`: the engine's slowest, rpm; below it the clutch slips.
    pub idle: f32,
    /// `MaxRpm`: the rev limiter, which cuts the torque.
    pub max_rpm: f32,
    /// The forward gears, first first, `forward` of them used (`TopGear`) of the
    /// `listed` its tuning gives: a gearbox part can use the spare ones.
    pub gears: [Gear; MAX_GEARS],
    pub forward: usize,
    pub listed: usize,
    pub reverse: Gear,
    /// `FinalGear`: the final drive ratio.
    pub final_drive: f32,
    /// `GearChangeTime`: seconds a shift takes, with no drive.
    pub change_time: f32,
    /// `TorqueSplit`: the front wheels' share of the drive (0 rear-wheel drive, 1
    /// front).
    pub front_drive: f32,
    /// `FrontBrakeTorqueVsSpeed`, `RearBrakeTorqueVsSpeed`: each wheel's brake,
    /// lb-ft, by mph.
    pub front_brake: Curve,
    pub rear_brake: Curve,
    /// `FrontWeightBias`: the front wheels' share of the weight, percent, by mph.
    pub front_weight: Curve,
    /// The driven tyres' peak longitudinal grip (`LongGripforZeroSlipAngle`'s
    /// `PeakGrip`, the rear's unless front-wheel drive), times the load.
    pub traction: f32,
    /// The tyres' peak braking grip, front and rear averaged.
    pub braking: f32,
    /// `DragCoefficient` times the frontal area (`InertiaBoxVehiclePhysics` width
    /// times height), m².
    pub drag_area: f32,
    /// The driven wheels' rolling radius (half `DiameterRear`, or `DiameterFront` for
    /// front-wheel drive), metres.
    pub wheel_radius: f32,
    /// The front and rear tyres' grip.
    pub tyres: [Tyre; 2],
    /// `InertiaBoxVehiclePhysics`: the box whose turning the body's is, width, height
    /// and length, metres.
    pub inertia_box: [f32; 3],
    /// `InertiaBoxCollision`: the box whose turning the body's is when it hits
    /// something (the GT-R's 2.5 × 1 × 5 m), width, height and length, metres;
    /// `inertia_box` where the tuning has none.
    pub collision_box: [f32; 3],
    /// `GravityScale`: how much of its weight pulls it down a slope (1 for all but the
    /// G63's 0.61; 1 where the tuning has none or makes no sense).
    pub gravity: f32,
}

/// The first instance of `p`.
pub(crate) fn first<'a>(p: &Partition<'a>) -> Result<crate::ebx::Object> {
    let Some(i) = p.instances.first() else {
        bail!("{}: no instances", p.name);
    };
    Ok(p.object(i))
}

/// The float `name` of `p`'s first instance.
pub(crate) fn value(p: &Partition, name: &str) -> Result<f32> {
    let v = float(p, first(p)?, name)?;
    if !v.is_finite() {
        bail!("{}: {name} is {v}", p.name);
    }
    Ok(v)
}

/// The float `name` of `p`'s first instance, which must be above 0.
pub(crate) fn positive(p: &Partition, name: &str) -> Result<f32> {
    let v = value(p, name)?;
    if v <= 0.0 {
        bail!("{}: {name} is {v}", p.name);
    }
    Ok(v)
}

/// The curve `name` of `p`'s first instance.
pub(crate) fn curve(p: &Partition, name: &str) -> Result<Curve> {
    let points: Vec<[f32; 3]> = elements(p, first(p)?, name)?
        .into_iter()
        .map(|v| vec3(p, Some(v)))
        .collect::<Result<_>>()?;
    Curve::new(&points).map_err(|e| crate::Error(format!("{}: {name}: {e}", p.name)))
}

/// The struct `name` of `p`'s first instance's float `inner`.
pub(crate) fn inner(p: &Partition, name: &str, inner: &str) -> Result<f32> {
    let Some(Value::Struct(o)) = field(p, first(p)?, name)? else {
        bail!("{}: no struct {name}", p.name);
    };
    let v = float(p, o, inner)?;
    if !v.is_finite() || v <= 0.0 {
        bail!("{}: {name}.{inner} is {v}", p.name);
    }
    Ok(v)
}

/// The largest gear efficiency taken: Heat's own go to 1.1 or so.
const MAX_EFFICIENCY: f32 = 2.0;

/// The gears of a transmission partition: `Gears`' reverse, neutral, then forward
/// gears, `TopGear` of them used, and how many are listed.
fn gears(p: &Partition) -> Result<(Gear, [Gear; MAX_GEARS], [usize; 2])> {
    let all = elements(p, first(p)?, "Gears")?
        .into_iter()
        .map(|v| {
            let Value::Struct(o) = v else {
                bail!("{}: a gear that isn't a GearData", p.name);
            };
            let f = |n: &str| float(p, o, n);
            Ok(Gear {
                ratio: f("GearRatio")?,
                efficiency: f("GearEfficiency")?,
                up_rpm: f("GearUpRPM")?,
                down_rpm: f("GearDownRPM")?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let top = value(p, "TopGear")?;
    let forward = all.len().saturating_sub(2).min(top.max(0.0) as usize);
    if forward == 0 || forward > MAX_GEARS {
        bail!("{}: {forward} forward gears", p.name);
    }
    let mut gears = [Gear::default(); MAX_GEARS];
    for (gear, read) in gears.iter_mut().zip(&all[2..]) {
        *gear = *read;
    }
    // Heat writes some gears' efficiency above 1 (1.03 for the Nissan 370Z's first): a
    // torque scale per gear as tuned, not a loss, so it is taken as written up to a
    // sane bound.
    let ok = |g: &Gear| g.ratio > 0.0 && g.efficiency > 0.0 && g.efficiency <= MAX_EFFICIENCY;
    if !ok(&all[0]) || !gears[..forward].iter().all(ok) {
        bail!("{}: a gear without a ratio or efficiency", p.name);
    }
    // Spare gears count up to the first that couldn't be driven in.
    let listed = gears.iter().take_while(|g| ok(g)).count();
    Ok((all[0], gears, [forward, listed]))
}

impl Powertrain {
    pub fn parse(t: &Tuning) -> Result<Self> {
        let (reverse, gears, [forward, listed]) = gears(t.transmission)?;
        let front_drive = value(t.transmission, "TorqueSplit")?.clamp(0.0, 1.0);
        let front_wheel = front_drive >= 1.0;
        let (driven, diameter) = if front_wheel {
            (t.tire_front, "DiameterFront")
        } else {
            (t.tire_rear, "DiameterRear")
        };
        let grip = |p: &Partition, braking: bool| {
            let curve = if braking {
                "BrakingLongGripforZeroSlipAngle"
            } else {
                "LongGripforZeroSlipAngle"
            };
            inner(p, curve, "PeakGrip")
        };
        let Some(Value::Struct(boxed)) =
            field(t.chassis, first(t.chassis)?, "InertiaBoxVehiclePhysics")?
        else {
            bail!("{}: no InertiaBoxVehiclePhysics", t.chassis.name);
        };
        let inertia_box = [
            float(t.chassis, boxed, "x")?,
            float(t.chassis, boxed, "y")?,
            float(t.chassis, boxed, "z")?,
        ];
        if inertia_box.iter().any(|v| !v.is_finite() || *v <= 0.0) {
            bail!(
                "{}: InertiaBoxVehiclePhysics is {inertia_box:?}",
                t.chassis.name
            );
        }
        let collision_box = match field(t.chassis, first(t.chassis)?, "InertiaBoxCollision")? {
            Some(Value::Struct(b)) => {
                let b = [
                    float(t.chassis, b, "x")?,
                    float(t.chassis, b, "y")?,
                    float(t.chassis, b, "z")?,
                ];
                if b.iter().all(|v| v.is_finite() && *v > 0.0) {
                    b
                } else {
                    inertia_box
                }
            }
            _ => inertia_box,
        };
        let [width, height, _] = inertia_box;
        let drag_area = positive(t.aero, "DragCoefficient")? * width * height;
        let p = Self {
            torque: curve(t.engine, "Torque")?,
            added: 0.0,
            induction: Induction::default(),
            friction: curve(t.engine, "EngineFrictionTorque")?,
            engine_braking: curve(t.engine, "EngineBrakingVsGear")?,
            idle: positive(t.engine, "Idle")?,
            max_rpm: positive(t.engine, "MaxRpm")?,
            gears,
            forward,
            listed,
            reverse,
            final_drive: positive(t.transmission, "FinalGear")?,
            change_time: value(t.transmission, "GearChangeTime")?.max(0.0),
            front_drive,
            front_brake: curve(t.brakes, "FrontBrakeTorqueVsSpeed")?,
            rear_brake: curve(t.brakes, "RearBrakeTorqueVsSpeed")?,
            front_weight: curve(t.chassis, "FrontWeightBias")?,
            traction: grip(driven, false)?,
            braking: (grip(t.tire_front, true)? + grip(t.tire_rear, true)?) / 2.0,
            drag_area,
            wheel_radius: positive(t.tire, diameter)? / 2.0,
            tyres: [Tyre::parse(t.tire_front)?, Tyre::parse(t.tire_rear)?],
            inertia_box,
            collision_box,
            gravity: value(t.chassis, "GravityScale")
                .ok()
                .filter(|g| (0.0..=4.0).contains(g))
                .unwrap_or(1.0),
        };
        if p.torque.peak() <= 0.0 || p.max_rpm <= p.idle || drag_area.is_nan() || drag_area <= 0.0 {
            bail!("{}: no torque, rev range or drag", t.engine.name);
        }
        Ok(p)
    }

    /// The engine's full-throttle torque at `rpm`, lb-ft, its parts' and its boost in
    /// it, the induction wound up.
    pub fn pull(&self, rpm: f32) -> f32 {
        (self.torque.at(rpm) + self.added) * (1.0 + self.induction.boost(rpm / self.max_rpm))
    }

    /// The most power it pulls with up to its rev limit, hp.
    pub fn power(&self) -> f32 {
        (1..=200)
            .map(|i| self.max_rpm * i as f32 / 200.0)
            .map(|rpm| self.pull(rpm) * rpm / 5252.0)
            .fold(0.0, f32::max)
    }

    /// The forward gear `n` (1 is first), or reverse for 0 and below; the top gear
    /// past it.
    pub fn gear(&self, n: i8) -> Gear {
        if n <= 0 {
            return self.reverse;
        }
        self.gears[(n as usize).min(self.forward) - 1]
    }

    /// The driven wheels' share of the car's weight at `mph`: all of it for
    /// four-wheel drive.
    pub fn driven_share(&self, mph: f32) -> f32 {
        let front = (self.front_weight.at(mph) / 100.0).clamp(0.0, 1.0);
        match self.front_drive {
            d if d <= 0.0 => 1.0 - front,
            d if d >= 1.0 => front,
            _ => 1.0,
        }
    }

    /// A 2017 Nissan GT-R's powertrain, its tuning's numbers: for tests.
    pub fn gtr() -> Self {
        let curve = |lo: [f32; 2], hi: [f32; 2], p: &[[f32; 3]]| {
            let mut e = vec![[lo[0], lo[1], 1.0], [hi[0], hi[1], p.len() as f32]];
            e.extend_from_slice(p);
            Curve::new(&e).expect("a curve")
        };
        let flat = |lo: [f32; 2], hi: [f32; 2]| curve(lo, hi, &[[0.0, 1.0, 0.0], [1.0, 1.0, 0.0]]);
        let gear = |ratio, efficiency, down_rpm| Gear {
            ratio,
            efficiency,
            up_rpm: 6950.0,
            down_rpm,
        };
        let mut gears = [Gear::default(); MAX_GEARS];
        gears[..6].copy_from_slice(&[
            gear(4.06, 0.88, 2000.0),
            gear(2.3, 0.93, 2209.0),
            gear(1.6, 0.91, 3705.0),
            gear(1.25, 0.94, 4504.0),
            gear(1.0, 0.96, 4845.0),
            gear(0.76, 0.97, 4845.0),
        ]);
        Self {
            torque: curve(
                [1000.0, 0.0],
                [7100.0, 458.0],
                &[
                    [0.0, 0.865, 55.969_116],
                    [0.081_666_66, 0.958_333_3, -27.973_24],
                    [0.165, 0.99, 0.998_627_4],
                    [0.377_049_18, 1.0, -1.206_791_9],
                    [0.786_885_26, 0.894_220_3, -1.323_343_4],
                    [0.883_333_3, 0.848_333_36, 5.480_331_4],
                    [0.950_819_7, 0.799_126_6, -47.259_97],
                    [1.0, 0.723_333_36, 117.638_89],
                ],
            ),
            added: 0.0,
            induction: Induction::default(),
            friction: curve(
                [1000.0, -180.0],
                [7100.0, 0.0],
                &[
                    [0.0, 0.833, -399.42],
                    [0.078, 0.272, 249.63],
                    [0.143, 0.197, -64.21],
                    [0.207, 0.133, 18.59],
                    [0.285, 0.065, -5.55],
                    [0.367, 0.0, 9.54],
                    [0.685, 0.103, -1.43],
                    [1.0, 0.222, -2.88],
                ],
            ),
            engine_braking: flat([-1.0, 0.0], [8.0, 1.0]),
            idle: 1000.0,
            max_rpm: 7350.0,
            gears,
            forward: 6,
            listed: 6,
            reverse: gear(3.31, 1.0, 0.0),
            final_drive: 3.7,
            change_time: 0.1,
            front_drive: 0.4,
            front_brake: curve(
                [0.0, 0.0],
                [250.0, 2050.0],
                &[[0.0, 0.827, 0.0], [0.243, 0.998, 0.0], [1.0, 1.0, 0.0]],
            ),
            rear_brake: flat([0.0, 0.0], [250.0, 1550.0]),
            front_weight: flat([0.0, 0.0], [250.0, 53.0]),
            traction: 1.7,
            braking: 1.8,
            drag_area: 0.25 * 1.906 * 1.358,
            wheel_radius: 0.7077 / 2.0,
            tyres: [Tyre::gtr_front(), Tyre::gtr_rear()],
            inertia_box: [1.906, 1.358, 4.675],
            collision_box: [2.5, 1.0, 5.0],
            gravity: 1.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_torque_curve_is_the_spline_through_its_points() {
        let t = Powertrain::gtr().torque;
        // At its points, their values: 458 lb-ft at 3300 rpm.
        assert!((t.at(1000.0) - 0.865 * 458.0).abs() < 0.01);
        assert!((t.at(1000.0 + 0.377_049_18 * 6100.0) - 458.0).abs() < 0.01);
        assert!((t.at(7100.0) - 0.723_333_36 * 458.0).abs() < 0.01);
        // Outside them, the ends'; between, smooth and near the straight line.
        assert_eq!(t.at(500.0), t.at(1000.0));
        assert_eq!(t.at(9000.0), t.at(7100.0));
        assert_eq!(t.at(f32::NAN), t.at(1000.0));
        let mid = t.at(1000.0 + 0.58 * 6100.0);
        assert!(mid > 0.894 * 458.0 && mid < 458.0, "{mid}");
        assert_eq!(t.peak(), 458.0);
    }

    #[test]
    fn the_second_derivatives_join_the_pieces_smoothly() {
        // The slope just left and right of an inner point agree.
        let t = Powertrain::gtr().torque;
        let x = 1000.0 + 0.165 * 6100.0;
        let slope = |a: f32, b: f32| (t.at(b) - t.at(a)) / (b - a);
        let (left, right) = (slope(x - 2.0, x), slope(x, x + 2.0));
        assert!((left - right).abs() < 0.01, "{left} {right}");
    }

    #[test]
    fn bad_curves_are_errors() {
        assert!(Curve::new(&[[0.0, 0.0, 1.0]]).is_err());
        assert!(Curve::new(&[[0.0, 0.0, 1.0], [1.0, 1.0, 2.0]]).is_err());
        let back = [
            [0.0, 0.0, 1.0],
            [1.0, 1.0, 2.0],
            [0.5, 0.0, 0.0],
            [0.2, 1.0, 0.0],
        ];
        assert!(Curve::new(&back).is_err());
        let nan = [[0.0, 0.0, 1.0], [1.0, f32::NAN, 1.0], [0.5, 0.0, 0.0]];
        assert!(Curve::new(&nan).is_err());
        // Repeated points (a step) are allowed and don't divide by zero.
        let step = [
            [0.0, 0.0, 1.0],
            [1.0, 1.0, 3.0],
            [0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
        ];
        let c = Curve::new(&step).unwrap();
        assert_eq!(c.at(1.0), 0.0);
        assert!((c.at(0.5) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn gears_and_the_driven_share() {
        let p = Powertrain::gtr();
        assert_eq!(p.gear(1).ratio, 4.06);
        assert_eq!(p.gear(6).ratio, 0.76);
        assert_eq!(p.gear(9).ratio, 0.76);
        assert_eq!(p.gear(-1).ratio, 3.31);
        assert_eq!(p.driven_share(50.0), 1.0);
        let rear = Powertrain {
            front_drive: 0.0,
            ..p
        };
        assert!((rear.driven_share(50.0) - 0.47).abs() < 1e-6);
        let front = Powertrain {
            front_drive: 1.0,
            ..p
        };
        assert!((front.driven_share(50.0) - 0.53).abs() < 1e-6);
    }

    /// The GT-R's powertrain as the store `NFSH_STORE` points at holds it.
    #[test]
    fn reads_the_gtrs_powertrain_from_the_store() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = crate::store::Store::open(std::path::Path::new(&dir)).unwrap();
        let car = crate::vehicle::read(&store, crate::vehicle::DEFAULT_CAR).unwrap();
        let (read, gtr) = (car.handling.powertrain, Powertrain::gtr());
        assert_eq!(read.torque, gtr.torque);
        assert_eq!(
            (read.forward, read.gears[..6].to_vec()),
            (6, gtr.gears[..6].to_vec())
        );
        assert_eq!(read.reverse.ratio, gtr.reverse.ratio);
        assert_eq!(
            (
                read.final_drive,
                read.idle,
                read.max_rpm,
                read.change_time,
                read.front_drive
            ),
            (3.7, 1000.0, 7350.0, 0.1, 0.4)
        );
        assert_eq!((read.traction, read.braking), (1.7, 1.8));
        assert!((read.drag_area - gtr.drag_area).abs() < 1e-6);
        assert!((read.wheel_radius - gtr.wheel_radius).abs() < 1e-6);
        for mph in [0.0, 30.0, 60.0, 150.0] {
            assert!((read.rear_brake.at(mph) - 1550.0).abs() < 1e-3);
            assert!((read.front_weight.at(mph) - 53.0).abs() < 1e-3);
        }
        assert!((read.front_brake.at(250.0) - 2050.0).abs() < 1e-2);
        assert!((read.friction.at(1000.0) - (-180.0 + 0.833 * 180.0)).abs() < 0.1);
        assert!((car.handling.top_speed - 230.0 * MPH).abs() < 1e-4);
    }
}
