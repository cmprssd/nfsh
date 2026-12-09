//! Heat's road network: the roads of Palm City as edges between nodes, each with its
//! lanes as curves, the lanes each lane leads on to, and the intersections
//! (`docs/FORMATS.md`, "The road network").

use std::collections::HashMap;

use crate::ebx::{Object, Partition, Ref, Value};
use crate::level::{Transform, elements, field, float, transform};
use crate::progression::ebx;
use crate::store::Store;
use crate::{Result, bail};

/// The partition holding the network: the level's own.
pub const LEVEL: &str = "levels/mainlevel/mainlevel";

/// A cubic curve in world space, with its length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Curve {
    /// The point at `t` (0 to 1) is `k[0] + k[1] t + k[2] t² + k[3] t³`.
    pub k: [[f32; 3]; 4],
    /// Metres from end to end.
    pub length: f32,
    /// `t` at each eighth of the length.
    pub eighths: [f32; 8],
}

impl Curve {
    pub fn point(&self, t: f32) -> [f32; 3] {
        std::array::from_fn(|i| {
            self.k[0][i] + t * (self.k[1][i] + t * (self.k[2][i] + t * self.k[3][i]))
        })
    }

    /// The curve's unit direction at `t`, toward its end; zero where it stands still.
    pub fn direction(&self, t: f32) -> [f32; 3] {
        let d: [f32; 3] = std::array::from_fn(|i| {
            self.k[1][i] + t * (2.0 * self.k[2][i] + t * 3.0 * self.k[3][i])
        });
        let len = d.iter().map(|v| v * v).sum::<f32>().sqrt();
        if len > 0.0 {
            d.map(|v| v / len)
        } else {
            [0.0; 3]
        }
    }

    /// `t` at `distance` metres from the start, straight between the eighths.
    pub fn t_at(&self, distance: f32) -> f32 {
        if self.length.is_nan() || self.length <= 0.0 {
            return 0.0;
        }
        let at = (distance / self.length).clamp(0.0, 1.0) * 8.0;
        let i = (at as usize).min(7);
        let from = if i == 0 { 0.0 } else { self.eighths[i - 1] };
        from + (at - i as f32) * (self.eighths[i] - from)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaneKind {
    Road,
    Shoulder,
    Median,
}

/// One lane of an edge, across the whole edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lane {
    pub kind: LaneKind,
    /// Whether it is driven from the edge's start to its end (else end to start).
    pub forward: bool,
    /// Its two sides at the edge's start and at its end, metres to the right of
    /// its middle, seen driving from start to end.
    pub start: [f32; 2],
    pub end: [f32; 2],
    pub length: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Roads,
    Offroad,
    Illegal,
    Plots,
}

/// The slower the less.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Speed {
    Slow,
    Medium,
    Fast,
}

/// A stretch of an edge: its middle and each lane's, all from the edge's start toward
/// its end, whichever way the lane is driven.
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub middle: Curve,
    /// One per lane, in [`Edge::lanes`]' order.
    pub lanes: Vec<Curve>,
}

/// A road between two nodes.
#[derive(Debug, Clone, PartialEq)]
pub struct Edge {
    /// Indices into [`Roads::nodes`].
    pub start: usize,
    pub end: usize,
    pub lanes: Vec<Lane>,
    pub segments: Vec<Segment>,
    /// Whether it may be driven start to end, and end to start.
    pub open: [bool; 2],
    pub layer: Layer,
    pub speed: Speed,
    /// Its share of the usual traffic, 0 for none.
    pub density: f32,
    pub length: f32,
}

/// A lane of one edge leading to a lane of another, at the node between them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Link {
    pub lane: usize,
    /// Index into [`Roads::edges`], and the lane of it.
    pub to_edge: usize,
    pub to_lane: usize,
    /// Whether a car driving one goes on along the other: both lanes are driven the same
    /// way through the node.
    pub continuous: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub transform: Transform,
    /// Index into [`Roads::intersections`].
    pub intersection: Option<usize>,
    /// The edges meeting here, each with the links its lanes have to the others.
    pub edges: Vec<(usize, Vec<Link>)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Intersection {
    pub transform: Transform,
    /// Indices into [`Roads::nodes`].
    pub nodes: Vec<usize>,
    pub yield_to_the_left: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Roads {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub intersections: Vec<Intersection>,
}

impl Roads {
    pub fn read(store: &Store) -> Result<Self> {
        let data = ebx(store, LEVEL)?;
        parse(&Partition::parse(&data)?)
    }

    /// The intersection `edge` is a way across: every two of an intersection's nodes have
    /// such an edge between them.
    pub fn across(&self, edge: usize) -> Option<usize> {
        let e = self.edges.get(edge)?;
        let at = |node: usize| self.nodes.get(node)?.intersection;
        at(e.start).filter(|_| at(e.start) == at(e.end))
    }

    /// Where a car at the end of `lane` of `edge` may drive on: the links at the node it
    /// is driven to whose lanes leave that node (the rest would be driven the wrong way).
    pub fn onward(&self, edge: usize, lane: usize) -> impl Iterator<Item = &Link> {
        let node = self.edges.get(edge).and_then(|e| {
            let forward = e.lanes.get(lane)?.forward;
            self.nodes.get(if forward { e.end } else { e.start })
        });
        node.into_iter()
            .flat_map(|n| &n.edges)
            .filter(move |(from, _)| *from == edge)
            .flat_map(|(_, links)| links)
            .filter(move |l| l.lane == lane && l.continuous)
    }
}

/// Where each instance of the network stands in its list.
struct Places(HashMap<usize, usize>);

impl Places {
    /// The place of the instance `v` refers to.
    fn of(&self, p: &Partition, v: Option<Value>) -> Result<usize> {
        match v {
            Some(Value::Class(Ref::Internal(i))) if self.0.contains_key(&i) => Ok(self.0[&i]),
            other => bail!("{}: {other:?} is not in the road network", p.name),
        }
    }

    fn all(&self, p: &Partition, o: Object, name: &str) -> Result<Vec<usize>> {
        (elements(p, o, name)?.into_iter())
            .map(|v| self.of(p, Some(v)))
            .collect()
    }
}

/// The network in the level's partition; an error if it holds none.
pub fn parse(p: &Partition) -> Result<Roads> {
    let of_type = |name: &str| -> (Vec<Object>, Places) {
        let found = (p.instances.iter().enumerate())
            .filter(|(_, i)| p.type_name(i.type_index) == name)
            .map(|(k, i)| (k, p.object(i)));
        let (at, objects): (Vec<usize>, Vec<Object>) = found.unzip();
        let places = at.into_iter().enumerate().map(|(n, k)| (k, n)).collect();
        (objects, Places(places))
    };
    let (edges, edge_at) = of_type("RoadEdge");
    let (nodes, node_at) = of_type("RoadNode2");
    let (intersections, intersection_at) = of_type("RoadIntersection");
    if edges.is_empty() || nodes.is_empty() {
        bail!("{}: no road network", p.name);
    }
    let roads = Roads {
        edges: (edges.into_iter())
            .map(|o| edge(p, o, &node_at))
            .collect::<Result<_>>()?,
        nodes: (nodes.into_iter())
            .map(|o| node(p, o, &edge_at, &intersection_at))
            .collect::<Result<_>>()?,
        intersections: (intersections.into_iter())
            .map(|o| {
                Ok(Intersection {
                    transform: transform(p, field(p, o, "Transform")?)?,
                    nodes: node_at.all(p, o, "Nodes")?,
                    yield_to_the_left: field(p, o, "YieldToTheLeft")? == Some(Value::Bool(true)),
                })
            })
            .collect::<Result<_>>()?,
    };
    // A link's lanes must be there, so whoever follows one needn't check.
    for (edge, links) in roads.nodes.iter().flat_map(|n| &n.edges) {
        for l in links {
            if l.lane >= roads.edges[*edge].lanes.len()
                || l.to_lane >= roads.edges[l.to_edge].lanes.len()
            {
                bail!("{}: road edge {edge}: no lane for {l:?}", p.name);
            }
        }
    }
    Ok(roads)
}

fn edge(p: &Partition, o: Object, nodes: &Places) -> Result<Edge> {
    let across = |name| -> Result<Vec<f32>> {
        (elements(p, o, name)?.into_iter())
            .map(|v| float(p, structure(p, Some(v))?, "x"))
            .collect()
    };
    let (starts, ends) = (across("StartPoints")?, across("EndPoints")?);
    // A lane lies between its point and the one after.
    let sides = |points: &[f32], l: Object, name| -> Result<[f32; 2]> {
        let i = whole(p, l, name)?;
        match (points.get(i), points.get(i + 1)) {
            (Some(&a), Some(&b)) => Ok([a, b]),
            _ => bail!("{}: lane point {i} of {}", p.name, points.len()),
        }
    };
    let lanes = (elements(p, o, "Lanes")?.into_iter())
        .map(|v| {
            let l = structure(p, Some(v))?;
            Ok(Lane {
                kind: match member(p, l, "LaneType")? {
                    "RoadLaneType_Road" => LaneKind::Road,
                    "RoadLaneType_Shoulder" => LaneKind::Shoulder,
                    "RoadLaneType_Median" => LaneKind::Median,
                    other => bail!("{}: lane type {other}", p.name),
                },
                forward: match member(p, l, "Direction")? {
                    "RoadLaneDirection_Forward" => true,
                    "RoadLaneDirection_Backward" => false,
                    other => bail!("{}: lane direction {other}", p.name),
                },
                start: sides(&starts, l, "StartPoint")?,
                end: sides(&ends, l, "EndPoint")?,
                length: float(p, l, "Distance")?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let segments = (elements(p, o, "Segments")?.into_iter())
        .map(|v| {
            let Value::Class(Ref::Internal(i)) = v else {
                bail!("{}: {v:?} is not a road segment", p.name);
            };
            let s = crate::level::instance_object(p, i)?;
            let segment = Segment {
                middle: curve(p, field(p, s, "Spline")?)?,
                lanes: (elements(p, s, "LaneSplines")?.into_iter())
                    .map(|v| curve(p, Some(v)))
                    .collect::<Result<_>>()?,
            };
            if segment.lanes.len() != lanes.len() {
                let (n, of) = (segment.lanes.len(), lanes.len());
                bail!("{}: {n} lane curves for {of} lanes", p.name);
            }
            Ok(segment)
        })
        .collect::<Result<_>>()?;
    Ok(Edge {
        start: nodes.of(p, field(p, o, "Start")?)?,
        end: nodes.of(p, field(p, o, "End")?)?,
        lanes,
        segments,
        open: match member(p, o, "AccessibleDirections")? {
            "AccessibleDirections_BothWays" => [true, true],
            "AccessibleDirections_OnlyForward" => [true, false],
            "AccessibleDirections_OnlyBackward" => [false, true],
            "AccessibleDirections_None" => [false, false],
            other => bail!("{}: road open {other}", p.name),
        },
        layer: match member(p, o, "RoadLayer")? {
            "RoadLayer_Roads" => Layer::Roads,
            "RoadLayer_Offroad" => Layer::Offroad,
            "RoadLayer_Illegal" => Layer::Illegal,
            "RoadLayer_Plots" => Layer::Plots,
            other => bail!("{}: road layer {other}", p.name),
        },
        speed: match member(p, o, "Speed")? {
            "RoadSpeed_Slow" => Speed::Slow,
            "RoadSpeed_Medium" => Speed::Medium,
            "RoadSpeed_Fast" => Speed::Fast,
            other => bail!("{}: road speed {other}", p.name),
        },
        density: float(p, o, "TrafficDensityScale")?,
        length: float(p, o, "Distance")?,
    })
}

fn node(p: &Partition, o: Object, edges: &Places, intersections: &Places) -> Result<Node> {
    let met = edges.all(p, o, "Edges")?;
    let links = elements(p, o, "LaneConnections")?;
    if met.len() != links.len() {
        let (n, of) = (links.len(), met.len());
        bail!("{}: {n} lane connections for {of} edges", p.name);
    }
    let links = links.into_iter().map(|v| {
        (elements(p, structure(p, Some(v))?, "LaneConnections")?.into_iter())
            .map(|v| {
                let l = structure(p, Some(v))?;
                Ok(Link {
                    lane: whole(p, l, "SourceLaneIndex")?,
                    to_edge: edges.of(p, field(p, l, "TargetEdge")?)?,
                    to_lane: whole(p, l, "TargetLaneIndex")?,
                    continuous: field(p, l, "IsContinuous")? == Some(Value::Bool(true)),
                })
            })
            .collect::<Result<Vec<_>>>()
    });
    Ok(Node {
        transform: transform(p, field(p, o, "Transform")?)?,
        intersection: match field(p, o, "Intersection")? {
            Some(Value::Class(Ref::Null)) => None,
            v => Some(intersections.of(p, v)?),
        },
        edges: (met.into_iter().zip(links))
            .map(|(e, l)| Ok((e, l?)))
            .collect::<Result<_>>()?,
    })
}

/// A `RoadDistanceMappedCubicBezier`: the curve's four rows, the length in the last
/// one's fourth column, and `t` at each eighth of the way.
fn curve(p: &Partition, v: Option<Value>) -> Result<Curve> {
    let mapped = structure(p, field(p, structure(p, v)?, "DistanceMapped")?)?;
    let form = structure(p, field(p, mapped, "MatrixForm")?)?;
    let m = structure(p, field(p, form, "Matrix")?)?;
    let mut k = [[0.0; 3]; 4];
    for (row, out) in k.iter_mut().enumerate() {
        for (column, out) in out.iter_mut().enumerate() {
            *out = float(p, m, &format!("m{}{}", row + 1, column + 1))?;
        }
    }
    let mut eighths = [0.0; 8];
    for (i, out) in eighths.iter_mut().enumerate() {
        *out = float(p, mapped, &format!("T{i}"))?;
    }
    let length = float(p, m, "m44")?;
    let numbers = k.as_flattened().iter().chain(&eighths).chain([&length]);
    if !numbers.copied().all(f32::is_finite) {
        bail!("{}: a road curve that isn't finite", p.name);
    }
    Ok(Curve { k, length, eighths })
}

fn structure(p: &Partition, v: Option<Value>) -> Result<Object> {
    match v {
        Some(Value::Struct(o)) => Ok(o),
        other => bail!("{}: {other:?} is not a struct", p.name),
    }
}

/// The name of the enum field `name`'s value.
fn member<'a>(p: &Partition<'a>, o: Object, name: &str) -> Result<&'a str> {
    if let Some(Value::Enum(n, ty)) = field(p, o, name)?
        && let Some(member) = p.enum_member(ty, n)
    {
        return Ok(member);
    }
    bail!("{}: {name} has no named value", p.name)
}

/// The index field `name`.
fn whole(p: &Partition, o: Object, name: &str) -> Result<usize> {
    let n = match field(p, o, name)? {
        Some(Value::Int(n)) => usize::try_from(n).ok(),
        Some(Value::UInt(n)) => usize::try_from(n).ok(),
        _ => None,
    };
    n.ok_or_else(|| crate::Error(format!("{}: {name} is not an index", p.name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
        (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
    }

    /// 80 m along x, each eighth of the way an eighth of `t`.
    fn straight() -> Curve {
        Curve {
            k: [[10.0, 1.0, 5.0], [80.0, 0.0, 0.0], [0.0; 3], [0.0; 3]],
            length: 80.0,
            eighths: std::array::from_fn(|i| (i + 1) as f32 / 8.0),
        }
    }

    #[test]
    fn a_curve_gives_its_point_and_direction_at_a_distance() {
        let c = straight();
        assert_eq!(c.point(c.t_at(0.0)), [10.0, 1.0, 5.0]);
        assert_eq!(c.point(c.t_at(25.0)), [35.0, 1.0, 5.0]);
        assert_eq!(c.point(c.t_at(80.0)), [90.0, 1.0, 5.0]);
        assert_eq!(c.direction(0.5), [1.0, 0.0, 0.0]);
        // Past either end it stays on the curve.
        assert_eq!(c.t_at(-5.0), 0.0);
        assert_eq!(c.t_at(500.0), 1.0);
    }

    #[test]
    fn a_distance_falls_between_uneven_eighths() {
        let mut c = straight();
        c.eighths[0] = 0.2;
        c.eighths[1] = 0.3;
        assert!((c.t_at(5.0) - 0.1).abs() < 1e-6);
        assert!((c.t_at(15.0) - 0.25).abs() < 1e-6);
        c.length = 0.0;
        assert_eq!(c.t_at(5.0), 0.0);
    }

    /// The store `NFSH_STORE` points at: Heat's whole network, its curves meeting its
    /// nodes, its lanes where their offsets say, and every way on leading straight from
    /// one lane's end into the next one's start.
    #[test]
    fn heats_roads() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).expect("store");
        let r = Roads::read(&store).expect("roads");
        assert_eq!(
            (r.edges.len(), r.nodes.len(), r.intersections.len()),
            (6418, 4233, 1007)
        );
        let share = |near: &[bool]| near.iter().filter(|n| **n).count() as f32 / near.len() as f32;
        let (mut ends, mut offsets) = (Vec::new(), Vec::new());
        for e in &r.edges {
            let (first, last) = (&e.segments[0], &e.segments[e.segments.len() - 1]);
            let start = &r.nodes[e.start].transform;
            ends.push(apart(first.middle.point(0.0), start.trans) < 0.1);
            ends.push(apart(last.middle.point(1.0), r.nodes[e.end].transform.trans) < 0.1);
            for w in e.segments.windows(2) {
                assert!(apart(w[0].middle.point(1.0), w[1].middle.point(0.0)) < 0.1);
            }
            // Right of the way from start to end, in Heat's right-handed space.
            let (d, u) = (first.middle.direction(0.0), start.up);
            let right = [
                d[1] * u[2] - d[2] * u[1],
                d[2] * u[0] - d[0] * u[2],
                d[0] * u[1] - d[1] * u[0],
            ];
            for (lane, curve) in e.lanes.iter().zip(&first.lanes) {
                let x = (lane.start[0] + lane.start[1]) / 2.0;
                let at = std::array::from_fn(|i| start.trans[i] + x * right[i]);
                offsets.push(apart(curve.point(0.0), at) < 0.2);
            }
        }
        assert!(share(&ends) > 0.99, "{}", share(&ends));
        assert!(share(&offsets) > 0.99, "{}", share(&offsets));
        // Where a lane is driven to (`finish`) or from.
        let tip = |edge: usize, lane: usize, finish: bool| {
            let e = &r.edges[edge];
            if e.lanes[lane].forward == finish {
                e.segments[e.segments.len() - 1].lanes[lane].point(1.0)
            } else {
                e.segments[0].lanes[lane].point(0.0)
            }
        };
        let (mut lanes, mut stuck) = (0, 0);
        for (i, e) in r.edges.iter().enumerate() {
            for (k, lane) in e.lanes.iter().enumerate() {
                if e.layer != Layer::Roads || lane.kind != LaneKind::Road {
                    continue;
                }
                let mut ways = 0;
                for n in r.onward(i, k) {
                    ways += 1;
                    let gap = apart(tip(i, k, true), tip(n.to_edge, n.to_lane, false));
                    assert!(gap < 0.1, "edge {i} lane {k} to {n:?}: {gap} m");
                }
                lanes += 1;
                stuck += usize::from(ways == 0);
            }
        }
        assert_eq!((lanes, stuck), (14547, 94));
    }
}
