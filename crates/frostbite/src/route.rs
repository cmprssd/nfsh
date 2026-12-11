//! A race's gates put in the order its own path drives them ([`along_path`]), for
//! [`crate::race`]: the list the gates come in is only nearly in order (see
//! `docs/FORMATS.md`, "Races").

use crate::level::Transform;
use crate::race::{Gate, HALF_HEIGHT, PATH_STEP, dist, dot, resample, sub};

/// How near its own road a circuit's path comes back, metres: every one of Heat's
/// closes within 15.
const CLOSED: f32 = 20.0;
/// How far from a gate's middle, along its line, the path may pass it and still be
/// the way through: seven of Heat's are passed 26 to 38 m out, their box 25.
const WIDE: f32 = 40.0;
/// How far past the path's line a gate passed wide reaches, for cars beside it.
const WIDE_MARGIN: f32 = 10.0;
/// How far past a sprint's path its finish may stand, metres (the farthest is 99),
/// and how far past the finish the path is then taken.
const FINISH_NEAR: f32 = 110.0;
const FINISH_PAST: f32 = 15.0;
/// A path starting farther than this from its grid, metres, is made to start at the
/// grid where it passes within [`CLOSED`] of it.
const GRID_FAR: f32 = 30.0;

/// A race's gates in driving order, the last its finish (a circuit's line), with its
/// path and laps made to agree with them.
#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    pub gates: Vec<Gate>,
    /// A circuit's goes round once, its end meeting its road again near its start; a
    /// sprint's goes through its finish.
    pub path: Vec<[f32; 3]>,
    /// 1 for a path that doesn't come round, whatever the event's lap count.
    pub laps: u32,
}

/// The gates `listed` in the order `path` crosses them from `grid`. One it crosses
/// more than once counts where the gates are spread most evenly, the list's order
/// parting two crossed together. A gate it passes wide is widened to it; one it never
/// comes by is left out. Without a path, or where it crosses none, all stay as given.
pub fn along_path(
    grid: &Transform,
    listed: Vec<Gate>,
    mut path: Vec<[f32; 3]>,
    laps: u32,
) -> Route {
    let given = (listed.clone(), path.clone());
    if path.len() < 2 {
        return Route {
            gates: listed,
            path,
            laps,
        };
    }
    let lap = if laps > 1 { close(&mut path) } else { None };
    start_at(grid.trans, &mut path, lap);
    let passed: Vec<(Gate, Vec<f32>)> = (listed.into_iter())
        .filter_map(|g| passes(g, &mut path, lap))
        .collect();
    if passed.is_empty() {
        let (gates, path) = given;
        return Route { gates, path, laps };
    }
    let length = lap.unwrap_or(path.len()) as f32;
    let mut order = spread(passed, length, lap.is_some());
    if lap.is_some() {
        // A lap ends on the line: the gate nearest the grid, before or past it.
        let start = nearest(&path, grid.trans).0 as f32;
        let off = |at: f32| {
            let d = (at - start).rem_euclid(length);
            d.min(length - d)
        };
        let line = (0..order.len())
            .min_by(|&a, &b| off(order[a].1).total_cmp(&off(order[b].1)))
            .unwrap_or(0);
        order.rotate_left(line + 1);
    }
    Route {
        gates: order.into_iter().map(|(g, _)| g).collect(),
        path,
        laps: if lap.is_some() { laps } else { 1 },
    }
}

/// The point of `path` nearest `p`, and how far it is.
fn nearest(path: &[[f32; 3]], p: [f32; 3]) -> (usize, f32) {
    (path.iter().enumerate())
        .map(|(k, q)| (k, dist(*q, p)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap_or((0, f32::INFINITY))
}

/// Cuts a path that comes round on its own road (Heat's run a lap and on) where it
/// first does, and says how many points a lap is; none if it doesn't come round.
fn close(path: &mut Vec<[f32; 3]>) -> Option<usize> {
    let last = path.len() - 1;
    let (j, d) = nearest(&path[..path.len() / 2], path[last]);
    if d > CLOSED {
        return None;
    }
    let lap = last - j;
    let first = (0..=j).find(|&k| dist(path[k], path[lap + k]) <= CLOSED)?;
    path.truncate(lap + first);
    Some(lap)
}

/// Starts a path that starts far from `grid` by it, where it passes it: a sprint's is
/// cut there, a circuit's `lap` turned round to it.
fn start_at(grid: [f32; 3], path: &mut Vec<[f32; 3]>, lap: Option<usize>) {
    let (k, d) = nearest(path, grid);
    if dist(path[0], grid) <= GRID_FAR || d > CLOSED || k + 1 >= path.len() {
        return;
    }
    path.drain(..lap.map_or(k, |lap| path.len() - lap));
    if let Some(lap) = lap {
        let (k, _) = nearest(path, grid);
        path.rotate_left(k % lap);
    }
}

/// Where the path crosses `g`, in points along it (round the `lap` of a circuit), and
/// the gate, widened to a path that only passes it wide. A sprint's path that stops
/// short of it is taken on through it. None if the path never comes by.
fn passes(mut g: Gate, path: &mut Vec<[f32; 3]>, lap: Option<usize>) -> Option<(Gate, Vec<f32>)> {
    let found = crossings(&g, path, lap);
    if !found.is_empty() {
        return Some((g, found));
    }
    let end = path[path.len() - 1];
    if lap.is_none() && dist(end, g.at.trans) <= FINISH_NEAR {
        let way = sub(g.at.trans, path[path.len() - 2]);
        let side = if dot(way, g.at.right) < 0.0 {
            -1.0
        } else {
            1.0
        };
        let past = std::array::from_fn(|k| g.at.trans[k] + side * FINISH_PAST * g.at.right[k]);
        let more = resample(&[end, g.at.trans, past], PATH_STEP);
        path.extend(&more[1..]);
        let found = crossings(&g, path, lap);
        return (!found.is_empty()).then_some((g, found));
    }
    let out = steps(path, lap)
        .filter_map(|(_, a, b)| g.meets(a, b))
        .filter(|&(across, up)| across <= WIDE && up <= HALF_HEIGHT)
        .map(|(across, _)| across)
        .min_by(f32::total_cmp)?;
    g.half_width = out + WIDE_MARGIN;
    let found = crossings(&g, path, lap);
    Some((g, found))
}

/// The path's steps, each with its first point's index: a circuit's last one goes
/// from its end to the road it meets.
fn steps(
    path: &[[f32; 3]],
    lap: Option<usize>,
) -> impl Iterator<Item = (usize, [f32; 3], [f32; 3])> + '_ {
    let last = path.len() - 1;
    let closing = lap.map(|lap| (last, path[last], path[path.len() - lap]));
    (path.windows(2).enumerate())
        .map(|(k, w)| (k, w[0], w[1]))
        .chain(closing)
}

fn crossings(g: &Gate, path: &[[f32; 3]], lap: Option<usize>) -> Vec<f32> {
    let mut at: Vec<f32> = steps(path, lap)
        .filter(|&(_, a, b)| g.crossed(a, b))
        .map(|(k, _, _)| lap.map_or(k, |lap| k % lap) as f32)
        .collect();
    at.sort_by(f32::total_cmp);
    at.dedup();
    at
}

/// The gates by where they are crossed, each once: of several crossings, the one that
/// makes the squares of the gaps between gates least.
fn spread(passed: Vec<(Gate, Vec<f32>)>, length: f32, round: bool) -> Vec<(Gate, f32)> {
    let mut at: Vec<f32> = passed.iter().map(|(_, c)| c[0]).collect();
    let gaps = |at: &[f32]| {
        let mut s = at.to_vec();
        s.sort_by(f32::total_cmp);
        let ends = if round {
            (s[0] + length - s[s.len() - 1]).powi(2)
        } else {
            s[0].powi(2) + (length - s[s.len() - 1]).powi(2)
        };
        ends + s.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum::<f32>()
    };
    for _ in 0..passed.len() {
        let mut moved = false;
        for (k, (_, crossed)) in passed.iter().enumerate() {
            for &c in crossed {
                let (was, before) = (at[k], gaps(&at));
                at[k] = c;
                if gaps(&at) < before - 0.5 {
                    moved = true;
                } else {
                    at[k] = was;
                }
            }
        }
        if !moved {
            break;
        }
    }
    let mut out: Vec<(Gate, f32)> = passed.into_iter().map(|(g, _)| g).zip(at).collect();
    out.sort_by(|a, b| a.1.total_cmp(&b.1));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::race::{self, HALF_WIDTH, Race};
    use crate::store::Store;

    /// A gate at (x, z) driven through along `way` (x, z).
    fn gate(x: f32, z: f32, way: [f32; 2]) -> Gate {
        Gate {
            at: Transform {
                right: [way[0], 0.0, way[1]],
                up: [0.0, 1.0, 0.0],
                forward: [-way[1], 0.0, way[0]],
                trans: [x, 0.0, z],
            },
            half_width: HALF_WIDTH,
        }
    }

    const EAST: [f32; 2] = [1.0, 0.0];

    fn at(r: &Route) -> Vec<[f32; 2]> {
        (r.gates.iter())
            .map(|g| [g.at.trans[0], g.at.trans[2]])
            .collect()
    }

    fn line(corners: &[[f32; 2]]) -> Vec<[f32; 3]> {
        let corners: Vec<[f32; 3]> = corners.iter().map(|&[x, z]| [x, 0.0, z]).collect();
        resample(&corners, PATH_STEP)
    }

    #[test]
    fn a_sprints_gates_follow_its_path_to_the_finish() {
        let gates = vec![
            gate(300.0, 0.0, EAST),
            // The finish, 8 m past the path's end.
            gate(508.0, 0.0, EAST),
            // Passed 30 m out; one far off the road.
            gate(200.0, 30.0, EAST),
            gate(100.0, 0.0, EAST),
            gate(250.0, 900.0, EAST),
        ];
        let path = line(&[[0.0, 0.0], [500.0, 0.0]]);
        let r = along_path(&Transform::IDENTITY, gates, path, 1);
        assert_eq!(
            at(&r),
            [[100.0, 0.0], [200.0, 30.0], [300.0, 0.0], [508.0, 0.0]]
        );
        assert_eq!(r.gates[1].half_width, 40.0);
        assert_eq!(r.gates[0].half_width, HALF_WIDTH);
        // The path is taken on 15 m past the finish.
        assert_eq!(r.path.last(), Some(&[523.0, 0.0, 0.0]));
        assert_eq!(unpassed(&r), None);
    }

    #[test]
    fn a_circuits_gates_end_on_the_line_by_its_grid() {
        // A 400 m square from the grid at the origin, east first, and on 100 m.
        let round = [
            [0.0, 0.0],
            [200.0, 0.0],
            [200.0, 200.0],
            [-200.0, 200.0],
            [-200.0, 0.0],
            [100.0, 0.0],
        ];
        let (line_at, first) = (gate(30.0, 0.0, EAST), gate(90.0, 0.0, EAST));
        let far = gate(0.0, 200.0, [-1.0, 0.0]);
        let listed = vec![far, first, line_at];
        let r = along_path(&Transform::IDENTITY, listed.clone(), line(&round), 3);
        assert_eq!(at(&r), [[90.0, 0.0], [0.0, 200.0], [30.0, 0.0]]);
        assert_eq!(r.laps, 3);
        // Cut to one lap: it ends a step short of where it began.
        assert_eq!(r.path.last(), Some(&[-5.0, 0.0, 0.0]));
        assert_eq!(unpassed(&r), None);
        // Starting far from its grid, it is turned round to start there.
        let far_grid = Transform {
            trans: [0.0, 0.0, 200.0],
            ..Transform::IDENTITY
        };
        let turned = along_path(&far_grid, listed.clone(), line(&round), 3);
        assert_eq!(turned.path[0], [0.0, 0.0, 200.0]);
        assert_eq!(turned.path.len(), r.path.len());
        assert_eq!(at(&turned), [[30.0, 0.0], [90.0, 0.0], [0.0, 200.0]]);
        assert_eq!(unpassed(&turned), None);
        // A path that doesn't come round is driven once, whatever the lap count.
        let r = along_path(&Transform::IDENTITY, listed, line(&round[..3]), 3);
        assert_eq!(r.laps, 1);
    }

    #[test]
    fn gates_side_by_side_on_a_road_driven_twice_are_shared_between_the_passes() {
        // Round a block and over the same road again, then off; two gates stand
        // together on that road.
        let path = line(&[
            [0.0, 0.0],
            [300.0, 0.0],
            [300.0, 300.0],
            [0.0, 300.0],
            [0.0, 0.0],
            [300.0, 0.0],
            [600.0, 0.0],
        ]);
        let (a, b) = (gate(150.0, 0.0, EAST), gate(160.0, 0.0, EAST));
        let top = gate(150.0, 300.0, [-1.0, 0.0]);
        let end = gate(590.0, 0.0, EAST);
        let r = along_path(&Transform::IDENTITY, vec![a, b, top, end], path, 1);
        assert_eq!(r.gates.len(), 4);
        assert_eq!(at(&r)[1], [150.0, 300.0]);
        assert_eq!(at(&r)[3], [590.0, 0.0]);
        assert_eq!(unpassed(&r), None);
    }

    #[test]
    fn without_a_path_the_gates_stay_as_listed() {
        let gates = vec![gate(300.0, 0.0, EAST), gate(100.0, 0.0, EAST)];
        let r = along_path(&Transform::IDENTITY, gates.clone(), Vec::new(), 2);
        assert_eq!((r.gates, r.laps), (gates, 2));
    }

    /// Drives the path, round again for each lap (and one more, as the line may come
    /// before the first gate); how far it got when a gate was never passed in turn.
    fn unpassed(r: &Route) -> Option<(u32, usize)> {
        let (mut next, mut laps) = (0, 0);
        let mut from = r.path[0];
        for _ in 0..=if r.laps > 1 { r.laps } else { 0 } {
            for &p in &r.path {
                if laps < r.laps && r.gates[next].crossed(from, p) {
                    next += 1;
                    if next == r.gates.len() {
                        (next, laps) = (0, laps + 1);
                    }
                }
                from = p;
            }
        }
        (laps < r.laps).then_some((laps, next))
    }

    /// Every race in the store `NFSH_STORE` points at passes its gates in turn along
    /// its path, laps and all.
    #[test]
    fn every_race_of_palm_city_can_be_finished_along_its_path() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(std::path::Path::new(&dir)).unwrap();
        let info = race::Info::read(&store).unwrap();
        let (mut whole, mut short) = (0, Vec::new());
        for name in race::names(&store) {
            let r = Race::read_with(&store, &name, &info).unwrap();
            if r.path.is_empty() {
                continue;
            }
            let route = Route {
                gates: r.gates,
                path: r.path,
                laps: r.laps,
            };
            match unpassed(&route) {
                None => whole += 1,
                Some(at) => short.push((name, at, route.gates.len())),
            }
        }
        eprintln!("{whole} races whole");
        assert!(short.is_empty(), "{short:?}");
        assert_eq!(whole, 154);
    }
}
