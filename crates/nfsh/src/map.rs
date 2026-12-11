//! The map: Palm City's roads seen from above, from Heat's road network
//! ([`frostbite::roads`]), with the player, tonight's or today's race starts, the
//! safehouses, the chasing cops and a waypoint. A minimap at the drive's bottom left,
//! turned with the car; the full map on M or a gamepad's North (Y, triangle), north up,
//! its cursor moved by the arrows, WASD, the d-pad or the left stick, a waypoint set on
//! Enter or South (on the race start, safehouse or road nearest the cursor), cleared on
//! Backspace or West, closed on M, Esc, East or Start. Nothing moves while it is open.
//!
//! nfsh's own drawing over the frame, not Heat's Rime map screens (decided by Claude,
//! pending review: DECISIONS "The map from the road network").

use std::collections::HashMap;
use std::sync::Arc;

use frostbite::roads::Roads;
use nfsh_render::{Align, Label, Shape};

use crate::drive::Driving;

/// A point seen from above: metres east and north. Frostbite's world is right-handed
/// with y up, so one facing +z has +x on the left: east is -x, north +z.
pub type Plan = [f32; 2];

pub fn plan(p: [f32; 3]) -> Plan {
    [-p[0], p[2]]
}

/// Metres between the points a road is drawn through.
const STEP: f32 = 12.0;
/// The side of the grid's cells the minimap looks its roads up in, metres.
const CELL: f32 = 256.0;
/// How far the full map's roads may stray from the road, metres: about a pixel.
const COARSE: f32 = 6.0;

/// The roads as lines in plan: every one, for the minimap, by grid cell; and fewer, for
/// the full map, straightened to within [`COARSE`].
pub struct Roadmap {
    lines: Vec<[Plan; 2]>,
    coarse: Vec<[Plan; 2]>,
    cells: HashMap<(i32, i32), Vec<u32>>,
    /// The corners of what they cover, west south and east north.
    pub lo: Plan,
    pub hi: Plan,
}

fn cell(p: Plan) -> (i32, i32) {
    ((p[0] / CELL).floor() as i32, (p[1] / CELL).floor() as i32)
}

fn sub(a: Plan, b: Plan) -> Plan {
    [a[0] - b[0], a[1] - b[1]]
}

fn length(a: Plan) -> f32 {
    a[0].hypot(a[1])
}

/// The point of the line `a` to `b` nearest `p`.
fn nearest_on(p: Plan, [a, b]: [Plan; 2]) -> Plan {
    let ab = sub(b, a);
    let len2 = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if len2 > 0.0 {
        (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    [a[0] + ab[0] * t, a[1] + ab[1] * t]
}

/// `points` kept only where the line through them strays more than `within` from them
/// (Douglas and Peucker's), the ends always.
fn straighten(points: &[Plan], within: f32) -> Vec<Plan> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut spans = vec![(0, points.len() - 1)];
    while let Some((a, b)) = spans.pop() {
        let line = [points[a], points[b]];
        let far = (a + 1..b)
            .map(|i| (i, length(sub(points[i], nearest_on(points[i], line)))))
            .max_by(|x, y| x.1.total_cmp(&y.1));
        if let Some((i, gap)) = far
            && gap > within
        {
            keep[i] = true;
            spans.extend([(a, i), (i, b)]);
        }
    }
    (points.iter().zip(keep))
        .filter_map(|(p, k)| k.then_some(*p))
        .collect()
}

impl Roadmap {
    /// Each edge of `roads` along its segments' middles, a point every [`STEP`] at most.
    pub fn of(roads: &Roads) -> Self {
        let mut map = Roadmap {
            lines: Vec::new(),
            coarse: Vec::new(),
            cells: HashMap::new(),
            lo: [f32::INFINITY; 2],
            hi: [f32::NEG_INFINITY; 2],
        };
        for edge in &roads.edges {
            let mut points: Vec<Plan> = Vec::new();
            for s in &edge.segments {
                let curve = &s.middle;
                let n = (curve.length / STEP).ceil().clamp(1.0, 256.0) as usize;
                for i in 0..=n {
                    let p = plan(curve.point(curve.t_at(curve.length * i as f32 / n as f32)));
                    let new = (points.last()).is_none_or(|&q| length(sub(p, q)) > 0.01);
                    if p.iter().all(|v| v.is_finite()) && new {
                        points.push(p);
                    }
                }
            }
            map.add(&points);
        }
        map
    }

    fn add(&mut self, points: &[Plan]) {
        for w in points.windows(2) {
            let i = self.lines.len() as u32;
            self.lines.push([w[0], w[1]]);
            let (a, b) = (cell(w[0]), cell(w[1]));
            for x in a.0.min(b.0)..=a.0.max(b.0) {
                for y in a.1.min(b.1)..=a.1.max(b.1) {
                    self.cells.entry((x, y)).or_default().push(i);
                }
            }
        }
        for p in points {
            self.lo = [self.lo[0].min(p[0]), self.lo[1].min(p[1])];
            self.hi = [self.hi[0].max(p[0]), self.hi[1].max(p[1])];
        }
        let fewer = straighten(points, COARSE);
        self.coarse.extend(fewer.windows(2).map(|w| [w[0], w[1]]));
    }

    /// The lines within `radius` metres of `at`, near enough: those in the cells the
    /// square round it touches, each once.
    pub fn near(&self, at: Plan, radius: f32) -> impl Iterator<Item = [Plan; 2]> + '_ {
        let (a, b) = (
            cell([at[0] - radius, at[1] - radius]),
            cell([at[0] + radius, at[1] + radius]),
        );
        let mut ids: Vec<u32> = (a.0..=b.0)
            .flat_map(|x| (a.1..=b.1).map(move |y| (x, y)))
            .filter_map(|c| self.cells.get(&c))
            .flatten()
            .copied()
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids.into_iter().map(|i| self.lines[i as usize])
    }

    /// The point on a road nearest `at`, if one is within `radius` metres.
    pub fn snap(&self, at: Plan, radius: f32) -> Option<Plan> {
        (self.near(at, radius))
            .map(|l| nearest_on(at, l))
            .map(|p| (p, length(sub(p, at))))
            .filter(|&(_, d)| d <= radius)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(p, _)| p)
    }

    pub fn lines(&self) -> usize {
        self.lines.len()
    }
}

/// How plan is drawn: the point at `centre` drawn at the screen's `at`, turned by
/// `turn` radians (counter-clockwise), `scale` pixels a metre; screen y runs down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub centre: Plan,
    pub turn: f32,
    pub scale: f32,
    pub at: [f32; 2],
}

impl View {
    pub fn screen(&self, p: Plan) -> [f32; 2] {
        let d = sub(p, self.centre);
        let (s, c) = self.turn.sin_cos();
        let (u, v) = (d[0] * c - d[1] * s, d[0] * s + d[1] * c);
        [self.at[0] + u * self.scale, self.at[1] - v * self.scale]
    }

    /// The minimap's: centred on a car with `heading` (degrees, as
    /// [`crate::drive::Car::heading`]), its way ahead up.
    pub fn ahead(centre: Plan, heading: f32, scale: f32, at: [f32; 2]) -> Self {
        View {
            centre,
            turn: -heading.to_radians(),
            scale,
            at,
        }
    }
}

/// What the map marks: a race's start, a safehouse, a chasing cop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Race,
    Safehouse,
    Cop,
}

impl Mark {
    fn colour(self) -> [f32; 4] {
        match self {
            Mark::Race => [0.25, 0.45, 1.0, 1.0],
            Mark::Safehouse => [0.2, 0.85, 0.3, 1.0],
            Mark::Cop => [1.0, 0.1, 0.1, 1.0],
        }
    }
}

/// A place marked: where, what, and its name (the race's, the safehouse's district).
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub at: Plan,
    pub mark: Mark,
    pub name: String,
}

/// The map's state in a drive: its roads, whether the full map is open and its cursor,
/// and the waypoint.
pub struct Map {
    pub roads: Arc<Roadmap>,
    pub open: bool,
    pub cursor: Plan,
    pub waypoint: Option<Plan>,
}

/// What the full map's keys and buttons do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Do {
    /// Opens it at the waypoint, else the player; closes it.
    Toggle,
    /// Sets the waypoint at the cursor.
    Set,
    Clear,
    Close,
}

/// On the full map, how near the cursor a place or road is picked, pixels.
const PICK_PX: f32 = 18.0;
/// How fast the cursor goes, in screen heights a second.
const CURSOR_SPEED: f32 = 0.6;

impl Map {
    pub fn new(roads: Arc<Roadmap>) -> Self {
        Map {
            roads,
            open: false,
            cursor: [0.0; 2],
            waypoint: None,
        }
    }

    /// The full map over a frame `w` by `h`: north up, all the roads in it, the cursor
    /// at the middle.
    pub fn view(&self, w: f32, h: f32) -> View {
        let span = sub(self.roads.hi, self.roads.lo);
        let room = [w * 0.9, h * 0.8];
        let scale = (room[0] / span[0].max(1.0)).min(room[1] / span[1].max(1.0));
        let middle = [
            (self.roads.lo[0] + self.roads.hi[0]) / 2.0,
            (self.roads.lo[1] + self.roads.hi[1]) / 2.0,
        ];
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            0.1
        };
        View {
            centre: middle,
            turn: 0.0,
            scale,
            at: [w / 2.0, h / 2.0],
        }
    }

    /// Does `what`, with the player at `player`, among `places`, over a frame `w` by `h`.
    pub fn act(&mut self, what: Do, player: Plan, places: &[Place], w: f32, h: f32) {
        match what {
            Do::Toggle if self.open => self.open = false,
            Do::Toggle => {
                self.open = true;
                self.cursor = self.waypoint.unwrap_or(player);
            }
            Do::Close => self.open = false,
            Do::Clear => self.waypoint = None,
            Do::Set => self.waypoint = Some(self.pick(places, w, h)),
        }
    }

    /// Where a waypoint set now goes: the place nearest the cursor within [`PICK_PX`],
    /// else the road, else the cursor itself.
    pub fn pick(&self, places: &[Place], w: f32, h: f32) -> Plan {
        let reach = PICK_PX / self.view(w, h).scale;
        let gap = |p: &Place| length(sub(p.at, self.cursor));
        (places.iter())
            .filter(|p| p.mark != Mark::Cop && gap(p) <= reach)
            .min_by(|a, b| gap(a).total_cmp(&gap(b)))
            .map(|p| p.at)
            .or_else(|| self.roads.snap(self.cursor, reach))
            .unwrap_or(self.cursor)
    }

    /// Moves the cursor along `way` (east, north; each -1 to 1) for `dt` seconds, over a
    /// frame `h` high, kept within the roads' bounds.
    pub fn steer(&mut self, way: [f32; 2], dt: f32, w: f32, h: f32) {
        let metres = CURSOR_SPEED * h / self.view(w, h).scale * dt.clamp(0.0, 0.1);
        for k in 0..2 {
            let step = way[k].clamp(-1.0, 1.0) * metres;
            if step.is_finite() {
                self.cursor[k] = (self.cursor[k] + step).clamp(self.roads.lo[k], self.roads.hi[k]);
            }
        }
    }
}

const ROAD: [f32; 4] = [0.75, 0.75, 0.78, 0.9];
const WAYPOINT: [f32; 4] = [1.0, 0.8, 0.1, 1.0];
const PLAYER: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const BACK: [f32; 4] = [0.0, 0.0, 0.0, 0.6];

/// A square mark `size` pixels wide at `at`, outlined in black, cut to `clip`.
fn dot(out: &mut Vec<Shape>, at: [f32; 2], size: f32, colour: [f32; 4], clip: Option<[f32; 4]>) {
    for (width, colour) in [(size + 2.0, [0.0, 0.0, 0.0, 0.9]), (size, colour)] {
        out.push(Shape {
            from: at,
            to: at,
            width,
            colour,
            clip,
        });
    }
}

/// The player as an arrow at `at` pointing along `ahead` (a unit screen direction).
fn arrow(out: &mut Vec<Shape>, at: [f32; 2], ahead: [f32; 2], size: f32, clip: Option<[f32; 4]>) {
    let across = [-ahead[1], ahead[0]];
    let tip = [at[0] + ahead[0] * size, at[1] + ahead[1] * size];
    let back = |side: f32| {
        [
            at[0] - ahead[0] * size * 0.6 + across[0] * side * size * 0.7,
            at[1] - ahead[1] * size * 0.6 + across[1] * side * size * 0.7,
        ]
    };
    for (width, colour) in [(size * 0.45, [0.0, 0.0, 0.0, 0.9]), (size * 0.3, PLAYER)] {
        for side in [-1.0, 1.0] {
            out.push(Shape {
                from: tip,
                to: back(side),
                width,
                colour,
                clip,
            });
        }
    }
}

/// `p` brought within `inner` (left top, right bottom) along the line from its middle.
fn inside(p: [f32; 2], inner: [f32; 4]) -> [f32; 2] {
    let c = [(inner[0] + inner[2]) / 2.0, (inner[1] + inner[3]) / 2.0];
    let half = [(inner[2] - inner[0]) / 2.0, (inner[3] - inner[1]) / 2.0];
    let d = sub(p, c);
    let over = (d[0].abs() / half[0].max(1e-3)).max(d[1].abs() / half[1].max(1e-3));
    if over <= 1.0 || !over.is_finite() {
        p
    } else {
        [c[0] + d[0] / over, c[1] + d[1] / over]
    }
}

impl Driving {
    /// The places the map marks: the races a free drive meets now (the night's by
    /// night), the safehouses and the chasing cops.
    pub fn places(&self) -> Vec<Place> {
        let mut out = Vec::new();
        if let Some(e) = &self.events {
            out.extend(e.starts().map(|r| Place {
                at: plan(r.start),
                mark: Mark::Race,
                name: r.title.clone(),
            }));
            out.extend(e.safehouses.iter().map(|s| Place {
                at: plan(s.at.trans),
                mark: Mark::Safehouse,
                name: s.district.clone(),
            }));
        }
        if let Some(c) = &self.cops {
            out.extend(c.cars.iter().take(c.chasing).map(|(_, d)| Place {
                at: plan(d.car.position),
                mark: Mark::Cop,
                name: "POLICE".into(),
            }));
        }
        out
    }

    /// Whether the full map is open: the drive is held under it.
    pub fn map_open(&self) -> bool {
        self.map.as_ref().is_some_and(|m| m.open)
    }

    /// Does `what` on the map, over a frame `w` by `h`; the map opens only on the road,
    /// not in a garage or a menu.
    pub fn map_act(&mut self, what: Do, w: f32, h: f32) {
        let free = self.garage.is_none() && self.menu.is_none();
        let places = self.places();
        let player = plan(self.car.position);
        if let Some(m) = &mut self.map
            && (free || m.open)
        {
            m.act(what, player, &places, w, h);
        }
    }

    /// The map's shapes and labels over a frame `w` by `h`: the full map when open, else
    /// the minimap; none without roads.
    pub fn map_overlay(&self, w: f32, h: f32) -> (Vec<Shape>, Vec<Label>) {
        let Some(m) = &self.map else {
            return (Vec::new(), Vec::new());
        };
        let places = self.places();
        if m.open {
            full(m, &places, plan(self.car.position), self.car.heading, w, h)
        } else {
            mini(m, &places, plan(self.car.position), self.car.heading, h)
        }
    }
}

/// The minimap's side as a share of the frame's height, and the metres from its middle
/// to its edge.
const MINI: f32 = 0.28;
const MINI_RADIUS: f32 = 260.0;

fn mini(m: &Map, places: &[Place], player: Plan, heading: f32, h: f32) -> (Vec<Shape>, Vec<Label>) {
    let side = h * MINI;
    let margin = h * 0.04;
    let rect = [margin, h - margin - side, margin + side, h - margin];
    let clip = Some(rect);
    let middle = [(rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0];
    let view = View::ahead(player, heading, side / 2.0 / MINI_RADIUS, middle);
    let mut out = vec![Shape {
        from: [rect[0], rect[1]],
        to: [rect[2], rect[3]],
        width: 0.0,
        colour: BACK,
        clip,
    }];
    let width = (h * 0.006).max(1.5);
    for [a, b] in m.roads.near(player, MINI_RADIUS * 1.5) {
        out.push(Shape {
            from: view.screen(a),
            to: view.screen(b),
            width,
            colour: ROAD,
            clip,
        });
    }
    let icon = h * 0.016;
    let inner = [
        rect[0] + icon,
        rect[1] + icon,
        rect[2] - icon,
        rect[3] - icon,
    ];
    for p in places {
        let s = view.screen(p.at);
        // Cops are seen only near; races and safehouses only inside.
        if s[0] >= rect[0] && s[0] <= rect[2] && s[1] >= rect[1] && s[1] <= rect[3] {
            dot(&mut out, s, icon, p.mark.colour(), clip);
        }
    }
    let mut labels = Vec::new();
    if let Some(wp) = m.waypoint {
        dot(
            &mut out,
            inside(view.screen(wp), inner),
            icon * 1.2,
            WAYPOINT,
            clip,
        );
        let metres = length(sub(wp, player));
        labels.push(Label {
            text: distance(metres),
            at: [rect[0], rect[1] - h * 0.012],
            size: h * 0.028,
            align: Align::Left,
        });
    }
    arrow(&mut out, middle, [0.0, -1.0], icon * 1.1, clip);
    (out, labels)
}

/// `metres` as Heat's HUD gives a distance: miles to a tenth, feet under a tenth.
fn distance(metres: f32) -> String {
    let miles = metres / 1609.344;
    if miles >= 0.1 {
        format!("{miles:.1} MI")
    } else {
        format!("{:.0} FT", (metres / 0.3048 / 10.0).round() * 10.0)
    }
}

fn full(
    m: &Map,
    places: &[Place],
    player: Plan,
    heading: f32,
    w: f32,
    h: f32,
) -> (Vec<Shape>, Vec<Label>) {
    let view = m.view(w, h);
    let mut out = vec![Shape {
        from: [0.0, 0.0],
        to: [w, h],
        width: 0.0,
        colour: [0.02, 0.03, 0.05, 1.0],
        clip: None,
    }];
    let width = (h * 0.002).max(1.0);
    out.extend(m.roads.coarse.iter().map(|&[a, b]| Shape {
        from: view.screen(a),
        to: view.screen(b),
        width,
        colour: ROAD,
        clip: None,
    }));
    let icon = h * 0.014;
    for p in places {
        dot(&mut out, view.screen(p.at), icon, p.mark.colour(), None);
    }
    if let Some(wp) = m.waypoint {
        dot(&mut out, view.screen(wp), icon * 1.3, WAYPOINT, None);
    }
    let (s, c) = heading.to_radians().sin_cos();
    // Forward is (-sin, cos) in plan; screen y runs down.
    arrow(&mut out, view.screen(player), [-s, -c], icon * 1.2, None);
    let cursor = view.screen(m.cursor);
    let arm = h * 0.02;
    for (from, to) in [
        ([cursor[0] - arm, cursor[1]], [cursor[0] + arm, cursor[1]]),
        ([cursor[0], cursor[1] - arm], [cursor[0], cursor[1] + arm]),
    ] {
        out.push(Shape {
            from,
            to,
            width: (h * 0.003).max(1.0),
            colour: PLAYER,
            clip: None,
        });
    }
    let size = h * 0.03;
    let mut labels = vec![
        Label {
            text: "MAP".into(),
            at: [h * 0.06, h * 0.08],
            size: h * 0.05,
            align: Align::Left,
        },
        Label {
            text: "ARROWS OR STICK: MOVE  ENTER OR (A): WAYPOINT  BACKSPACE OR (X): CLEAR  \
                   M OR (B): CLOSE"
                .into(),
            at: [h * 0.06, h * 0.96],
            size: size * 0.6,
            align: Align::Left,
        },
    ];
    let reach = PICK_PX / view.scale;
    let under = (places.iter())
        .filter(|p| length(sub(p.at, m.cursor)) <= reach)
        .min_by(|a, b| length(sub(a.at, m.cursor)).total_cmp(&length(sub(b.at, m.cursor))));
    if let Some(p) = under {
        labels.push(Label {
            text: p.name.to_uppercase(),
            at: [cursor[0] + arm * 1.2, cursor[1] - arm * 0.6],
            size,
            align: Align::Left,
        });
    }
    labels.push(Label {
        text: distance(length(sub(m.cursor, player))),
        at: [cursor[0] + arm * 1.2, cursor[1] + arm * 1.4],
        size: size * 0.7,
        align: Align::Left,
    });
    (out, labels)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3
    }

    /// A grid of straight roads: east-west at y 0 and 100, x 0 to 1000.
    fn roads() -> Roadmap {
        let mut m = Roadmap {
            lines: Vec::new(),
            coarse: Vec::new(),
            cells: HashMap::new(),
            lo: [f32::INFINITY; 2],
            hi: [f32::NEG_INFINITY; 2],
        };
        for y in [0.0, 100.0] {
            let points: Vec<Plan> = (0..=100).map(|i| [i as f32 * 10.0, y]).collect();
            m.add(&points);
        }
        m
    }

    #[test]
    fn plan_has_east_at_minus_x_and_north_at_z() {
        assert_eq!(plan([3.0, 9.0, 4.0]), [-3.0, 4.0]);
    }

    #[test]
    fn the_minimap_turns_the_way_ahead_up_and_the_right_right() {
        // Heading 90: facing +x, which is west in plan; the car's right is north.
        let v = View::ahead([0.0, 0.0], 90.0, 2.0, [100.0, 100.0]);
        assert!(close(v.screen([-10.0, 0.0]), [100.0, 80.0]), "ahead is up");
        assert!(
            close(v.screen([0.0, 10.0]), [120.0, 100.0]),
            "right is right"
        );
        // Heading 0: facing +z, north.
        let v = View::ahead([5.0, 5.0], 0.0, 1.0, [0.0, 0.0]);
        assert!(close(v.screen([5.0, 15.0]), [0.0, -10.0]));
        assert!(close(v.screen([15.0, 5.0]), [10.0, 0.0]), "east is right");
    }

    #[test]
    fn the_full_map_shows_every_road_north_up() {
        let m = map();
        let v = m.view(1280.0, 720.0);
        for corner in [[0.0, 0.0], [1000.0, 100.0], [0.0, 100.0]] {
            let [x, y] = v.screen(corner);
            assert!(
                (0.0..=1280.0).contains(&x) && (0.0..=720.0).contains(&y),
                "{corner:?}"
            );
        }
        let (south, north) = (v.screen([500.0, 0.0]), v.screen([500.0, 100.0]));
        assert!(north[1] < south[1] && (north[0] - south[0]).abs() < 1e-3);
    }

    #[test]
    fn straightening_keeps_the_ends_and_the_bends() {
        let line: Vec<Plan> = (0..=10).map(|i| [i as f32, 0.0]).collect();
        assert_eq!(straighten(&line, 1.0), vec![[0.0, 0.0], [10.0, 0.0]]);
        let bend = [[0.0, 0.0], [5.0, 0.1], [10.0, 0.0], [10.0, 10.0]];
        assert_eq!(
            straighten(&bend, 1.0),
            vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]]
        );
    }

    #[test]
    fn the_roads_near_a_point_and_the_nearest_on_them() {
        let m = roads();
        assert_eq!(m.lines(), 200);
        assert_eq!((m.lo, m.hi), ([0.0, 0.0], [1000.0, 100.0]));
        assert_eq!(m.coarse.len(), 2, "two straight roads, one line each");
        let near: Vec<_> = m.near([500.0, 0.0], 50.0).collect();
        assert!(near.iter().all(|[a, _]| a[0] >= 0.0 && a[0] < 1024.0));
        assert!(near.iter().any(|[a, _]| a[0] == 500.0 && a[1] == 0.0));
        assert_eq!(m.snap([503.0, 30.0], 40.0), Some([503.0, 0.0]));
        assert_eq!(m.snap([503.0, 70.0], 40.0), Some([503.0, 100.0]));
        assert_eq!(m.snap([503.0, 50.0], 40.0), None);
    }

    fn map() -> Map {
        Map::new(Arc::new(roads()))
    }

    #[test]
    fn a_waypoint_goes_on_the_place_or_road_near_the_cursor() {
        let mut m = map();
        let (w, h) = (1280.0, 720.0);
        let reach = PICK_PX / m.view(w, h).scale;
        let places = [
            Place {
                at: [300.0, 40.0],
                mark: Mark::Race,
                name: "A".into(),
            },
            Place {
                at: [600.0, 5.0],
                mark: Mark::Cop,
                name: "POLICE".into(),
            },
        ];
        m.act(Do::Toggle, [10.0, 0.0], &places, w, h);
        assert!(m.open && m.cursor == [10.0, 0.0], "opens on the player");
        m.cursor = [300.0 + reach * 0.5, 40.0];
        m.act(Do::Set, [10.0, 0.0], &places, w, h);
        assert_eq!(m.waypoint, Some([300.0, 40.0]), "the race");
        // A cop isn't picked: the road under it is.
        m.cursor = [600.0, 5.0];
        m.act(Do::Set, [10.0, 0.0], &places, w, h);
        assert_eq!(m.waypoint, Some([600.0, 0.0]));
        // Away from both roads, the cursor itself.
        assert!(reach < 50.0);
        m.cursor = [700.0, 50.0];
        m.act(Do::Set, [10.0, 0.0], &places, w, h);
        assert_eq!(m.waypoint, Some([700.0, 50.0]));
        m.act(Do::Clear, [10.0, 0.0], &places, w, h);
        assert_eq!(m.waypoint, None);
        m.act(Do::Toggle, [10.0, 0.0], &places, w, h);
        assert!(!m.open);
    }

    #[test]
    fn the_cursor_moves_within_the_roads() {
        let mut m = map();
        m.cursor = [500.0, 50.0];
        m.steer([1.0, 0.0], 0.05, 1280.0, 720.0);
        assert!(m.cursor[0] > 500.0 && m.cursor[1] == 50.0);
        for _ in 0..1000 {
            m.steer([-1.0, 1.0], 0.1, 1280.0, 720.0);
        }
        assert_eq!(m.cursor, [0.0, 100.0]);
        m.steer([f32::NAN, 0.0], 0.1, 1280.0, 720.0);
        assert_eq!(m.cursor, [0.0, 100.0]);
    }

    #[test]
    fn a_mark_off_the_minimap_is_kept_at_its_edge() {
        let inner = [0.0, 0.0, 100.0, 100.0];
        assert_eq!(inside([50.0, 20.0], inner), [50.0, 20.0]);
        assert_eq!(inside([250.0, 50.0], inner), [100.0, 50.0]);
        assert_eq!(inside([50.0, -150.0], inner), [50.0, 0.0]);
    }

    #[test]
    fn distances_read_in_miles_or_feet() {
        assert_eq!(distance(1609.344 * 2.34), "2.3 MI");
        assert_eq!(distance(50.0), "160 FT");
    }

    /// Heat's roads from the store `NFSH_STORE` points at: how many lines each map
    /// draws, and the city's extent.
    #[test]
    fn heats_roads_as_a_map() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = frostbite::store::Store::open(std::path::Path::new(&dir)).unwrap();
        let roads = Roads::read(&store).unwrap();
        let m = Roadmap::of(&roads);
        eprintln!(
            "{} edges: {} lines, {} on the full map; {:?} to {:?}",
            roads.edges.len(),
            m.lines.len(),
            m.coarse.len(),
            m.lo,
            m.hi
        );
        let span = sub(m.hi, m.lo);
        assert!(
            span[0] > 3000.0 && span[1] > 3000.0,
            "Palm City is kilometres across"
        );
        assert!(m.coarse.len() < m.lines.len() / 2);
        let near = m.near(plan([0.0; 3]), MINI_RADIUS * 1.5).count();
        eprintln!("{near} lines near the middle");
    }
}
