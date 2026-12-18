use crate::model::{Opening, P, ReferenceLine, Wall, add, cross, dot, length, mul, perp, sub};

// CAD wall-face extraction can stop a little short of the intersection of two strips.
const MAX_GAP: f64 = 0.18;
const HEIGHT_TOLERANCE: f64 = 0.003;
const END_EPSILON: f64 = 1e-7;
const COLLINEAR_TOLERANCE: f64 = 0.001;

/// The longitudinal stations of the right and left corners of each wall end.
pub(crate) type WallEnds = [[f64; 2]; 2];

struct Run {
    a: P,
    u: P,
    span: f64,
    half: f64,
    z: [f64; 2],
    cuts: Vec<[f64; 2]>,
}

impl Run {
    fn new(wall: &Wall, level_height: f64, cuts: &[(&Opening, f64)]) -> Self {
        let d = sub(wall.b, wall.a);
        let span = length(d);
        let u = if span > END_EPSILON {
            mul(d, 1.0 / span)
        } else {
            [0.0; 2]
        };
        let height = wall.height.unwrap_or(level_height);
        Self {
            a: add(wall.a, mul(perp(u), wall.offset)),
            u,
            span,
            half: wall.thickness * 0.5,
            z: [wall.base, wall.base + height],
            cuts: cuts
                .iter()
                .filter(|(o, _)| o.sill < height && o.sill + o.height > 0.0)
                .map(|(o, x)| [(x - o.width / 2.0).max(0.0), (x + o.width / 2.0).min(span)])
                .collect(),
        }
    }

    fn point(&self, x: f64) -> P {
        add(self.a, mul(self.u, x))
    }

    fn station(&self, point: P) -> f64 {
        dot(self.u, sub(point, self.a))
    }

    fn end(&self, end: usize) -> f64 {
        if end == 0 { 0.0 } else { self.span }
    }

    fn outward(&self, end: usize) -> P {
        mul(self.u, if end == 0 { -1.0 } else { 1.0 })
    }

    fn skin(&self, side: f64) -> P {
        add(self.a, mul(perp(self.u), side * self.half))
    }

    fn overlaps_opening(&self, [lo, hi]: [f64; 2]) -> bool {
        self.cuts
            .iter()
            .any(|&[a, b]| a < hi + END_EPSILON && b > lo - END_EPSILON)
    }

    fn allows(&self, end: usize, corners: [f64; 2]) -> bool {
        let base = self.end(end);
        let [mut lo, mut hi] = corners;
        if lo > hi {
            std::mem::swap(&mut lo, &mut hi);
        }
        // Moving opposite ends must leave room for the original wall and its hosted openings.
        (if end == 0 {
            hi < self.span * 0.5
        } else {
            lo > self.span * 0.5
        }) && !self.overlaps_opening([lo.min(base), hi.max(base)])
    }
}

fn intersection(a: P, u: P, b: P, v: P) -> P {
    add(a, mul(u, cross(sub(b, a), v) / cross(u, v)))
}

pub(crate) struct WallAssembly {
    pub wall: Wall,
    pub sources: Vec<usize>,
}

/// Merge the through wall before solving corners, so branch walls join to a single face.
pub(crate) fn consolidate_walls(
    walls: &[Wall],
    height: f64,
    openings: &[Vec<(&Opening, f64)>],
    reference: &[ReferenceLine],
) -> Vec<WallAssembly> {
    let runs: Vec<_> = walls
        .iter()
        .zip(openings)
        .map(|(wall, cuts)| Run::new(wall, height, cuts))
        .collect();
    let mut visited = vec![false; walls.len()];
    let mut assemblies = Vec::new();
    for (seed_index, seed) in runs.iter().enumerate() {
        if visited[seed_index] {
            continue;
        }
        let mut intervals = Vec::new();
        for (i, run) in runs.iter().enumerate().skip(seed_index) {
            if visited[i] || (i != seed_index && !same_strip(seed_index, i, walls, &runs)) {
                continue;
            }
            visited[i] = true;
            let a = seed.station(run.a);
            let b = seed.station(run.point(run.span));
            intervals.push((a.min(b), a.max(b), i));
        }
        intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut low, mut high, mut last) = intervals[0];
        let mut sources = vec![last];
        for (start, stop, index) in intervals.into_iter().skip(1) {
            let join = [high.min(start), high.max(start)];
            let clear = [last, index].iter().all(|&i| {
                let [a, b] = join.map(|p| runs[i].station(seed.point(p)));
                !runs[i].overlaps_opening([
                    a.min(b) - COLLINEAR_TOLERANCE,
                    a.max(b) + COLLINEAR_TOLERANCE,
                ])
            });
            if clear
                && (start - high <= MAX_GAP
                    || evidenced_break(seed, [high, start], &runs, reference))
            {
                sources.push(index);
                if stop > high {
                    high = stop;
                    last = index;
                }
            } else {
                assemblies.push(assembly(walls, seed, [low, high], sources));
                (low, high, last) = (start, stop, index);
                sources = vec![last];
            }
        }
        assemblies.push(assembly(walls, seed, [low, high], sources));
    }
    assemblies.sort_by_key(|a| a.sources[0]);
    assemblies
}

fn same_strip(a: usize, b: usize, walls: &[Wall], runs: &[Run]) -> bool {
    let p = &runs[a];
    let q = &runs[b];
    walls[a].exterior == walls[b].exterior
        && (p.half - q.half).abs() < 1e-5
        && p.z.iter().zip(q.z).all(|(x, y)| (x - y).abs() < 1e-5)
        && cross(p.u, q.u).abs() < 1e-4
        && [q.a, q.point(q.span)]
            .into_iter()
            .all(|xy| cross(p.u, sub(xy, p.a)).abs() <= COLLINEAR_TOLERANCE)
}

fn assembly(walls: &[Wall], axis: &Run, extent: [f64; 2], mut sources: Vec<usize>) -> WallAssembly {
    sources.sort_unstable();
    let mut wall = walls[sources[0]].clone();
    if sources.len() > 1 {
        let [a, b] = extent.map(|station| axis.point(station));
        // Follow the original direction of the representative for stable door handing and metadata.
        (wall.a, wall.b) = if dot(axis.u, sub(wall.b, wall.a)) >= 0.0 {
            (a, b)
        } else {
            (b, a)
        };
        wall.offset = 0.0;
    }
    WallAssembly { wall, sources }
}

fn evidenced_break(
    seed: &Run,
    [low, high]: [f64; 2],
    runs: &[Run],
    reference: &[ReferenceLine],
) -> bool {
    if high - low > 0.65 {
        return false;
    }
    let middle = seed.point((low + high) * 0.5);
    let supported = runs.iter().any(|branch| {
        let angle = cross(seed.u, branch.u).abs();
        if angle < 0.95
            || length(sub(
                branch.point(branch.station(middle).clamp(0.0, branch.span)),
                middle,
            )) > seed.half + branch.half + 0.025
            || branch.z[0] > seed.z[0] + HEIGHT_TOLERANCE
            || branch.z[1] < seed.z[1] - HEIGHT_TOLERANCE
        {
            return false;
        }
        let cross_at = intersection(seed.a, seed.u, branch.a, branch.u);
        let x = seed.station(cross_at);
        let width = branch.half / angle;
        let y = branch.station(cross_at);
        let reach = seed.half / angle;
        x - width <= low + 0.005
            && x + width >= high - 0.005
            && (x - (low + high) * 0.5).abs() < 0.025
            && y >= -reach - 0.005
            && y <= branch.span + reach + 0.005
            && !branch.overlaps_opening([y - reach, y + reach])
    });
    supported
        || [-seed.half, seed.half].into_iter().any(|face| {
            let mut spans = Vec::new();
            for line in reference
                .iter()
                .filter(|line| matches!(line.layer.as_str(), "WALL" | "BIM-WALL-FACE"))
            {
                if [line.a, line.b]
                    .into_iter()
                    .any(|p| (cross(seed.u, sub(p, seed.a)) - face).abs() > COLLINEAR_TOLERANCE)
                {
                    continue;
                }
                let a = seed.station(line.a);
                let b = seed.station(line.b);
                if a.max(b) >= low && a.min(b) <= high {
                    spans.push([a.min(b), a.max(b)]);
                }
            }
            spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
            let mut cursor = low;
            for [a, b] in spans {
                if a > cursor + COLLINEAR_TOLERANCE {
                    break;
                }
                cursor = cursor.max(b);
                if cursor >= high - COLLINEAR_TOLERANCE {
                    return true;
                }
            }
            false
        })
}

struct Pair {
    ends: [(usize, usize); 2],
    stations: [[f64; 2]; 2],
    straight: bool,
    score: f64,
}

fn join_pair(a: &Run, i: usize, b: &Run, j: usize) -> Option<([[f64; 2]; 2], bool, f64)> {
    let p = a.point(a.end(i));
    let q = b.point(b.end(j));
    let u = a.outward(i);
    let v = b.outward(j);
    let angle = cross(u, v).abs();
    let gap = length(sub(q, p));
    if angle < 0.035 {
        let advance = dot(u, sub(q, p));
        let shift = cross(u, sub(q, p)).abs();
        if dot(u, v) > -0.998
            || !(-0.04..=MAX_GAP).contains(&advance)
            || shift > (0.22 * a.half.min(b.half)).min(0.025)
        {
            return None;
        }
        let mid = mul(add(p, q), 0.5);
        let seam = perp(sub(u, v));
        let cap = |w: &Run, end| {
            if gap <= END_EPSILON {
                [w.end(end); 2]
            } else {
                [-1.0, 1.0].map(|side| w.station(intersection(w.skin(side), w.u, mid, seam)))
            }
        };
        return Some(([cap(a, i), cap(b, j)], true, gap));
    }
    if angle < 0.65 || gap > MAX_GAP * 2.0 + a.half + b.half {
        return None;
    }
    let joint = intersection(a.a, a.u, b.a, b.u);
    let a_distance = (a.station(joint) - a.end(i)).abs();
    let b_distance = (b.station(joint) - b.end(j)).abs();
    if a_distance > b.half / angle + MAX_GAP || b_distance > a.half / angle + MAX_GAP {
        return None;
    }
    // Pair the inside faces together and the outside faces together at the corner.
    let flip = if i == j { -1.0 } else { 1.0 };
    let points = [-1.0, 1.0].map(|side| intersection(a.skin(side), a.u, b.skin(flip * side), b.u));
    let mut second = points.map(|p| b.station(p));
    if flip < 0.0 {
        second.swap(0, 1);
    }
    Some((
        [points.map(|p| a.station(p)), second],
        false,
        a_distance + b_distance,
    ))
}

fn butt_end(
    source: &Run,
    end: usize,
    target_index: usize,
    runs: &[Run],
    ends: &[WallEnds],
) -> Option<([f64; 2], f64)> {
    let target = &runs[target_index];
    let along = source.outward(end);
    let angle = cross(along, target.u);
    if angle.abs() < 0.65
        || target.z[0] > source.z[0] + HEIGHT_TOLERANCE
        || target.z[1] < source.z[1] - HEIGHT_TOLERANCE
    {
        return None;
    }
    let p = source.point(source.end(end));
    let near = target.skin(angle.signum());
    let advance = cross(target.u, sub(near, p)) / cross(target.u, along);
    if advance > MAX_GAP || advance < -target.half / angle.abs() - 0.025 {
        return None;
    }
    let points = [-1.0, 1.0].map(|side| intersection(source.skin(side), source.u, near, target.u));
    let target_side = usize::from(angle > 0.0);
    let [a, b] = points.map(|p| target.station(p));
    if !supported_face(
        target_index,
        target_side,
        [a.min(b), a.max(b)],
        source.z,
        runs,
        ends,
    ) {
        return None;
    }
    Some((points.map(|p| source.station(p)), advance.abs()))
}

fn supported_face(
    target_index: usize,
    side: usize,
    [lo, hi]: [f64; 2],
    z: [f64; 2],
    runs: &[Run],
    ends: &[WallEnds],
) -> bool {
    let target = &runs[target_index];
    let edge = ends[target_index];
    if lo >= edge[0][side] - 1e-5 && hi <= edge[1][side] + 1e-5 {
        return !target.overlaps_opening([lo, hi]);
    }
    if lo > edge[1][side] + 0.0005 || hi < edge[0][side] - 0.0005 {
        return false;
    }

    // A through wall can be split into collinear pieces right at this T junction.
    let sign = [-1.0, 1.0][side];
    let face = target.skin(sign);
    let normal = perp(target.u);
    let mut spans = Vec::new();
    for (run, cap) in runs.iter().zip(ends) {
        if cross(target.u, run.u).abs() > 1e-5
            || run.z[0] > z[0] + HEIGHT_TOLERANCE
            || run.z[1] < z[1] - HEIGHT_TOLERANCE
        {
            continue;
        }
        let sign = sign * dot(target.u, run.u).signum();
        let skin = run.skin(sign);
        if dot(normal, sub(skin, face)).abs() > 0.0005 {
            continue;
        }
        let end = usize::from(sign > 0.0);
        let [a, b] = cap.map(|stations| target.station(add(skin, mul(run.u, stations[end]))));
        let start = lo.max(a.min(b));
        let stop = hi.min(a.max(b));
        if stop <= start + 1e-7 {
            continue;
        }
        let [from, to] = [start, stop].map(|station| run.station(target.point(station)));
        if !run.overlaps_opening([from.min(to), from.max(to)]) {
            spans.push([start, stop]);
        }
    }
    spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut cursor = lo;
    for [start, stop] in spans {
        if start > cursor + 0.0005 {
            break;
        }
        cursor = cursor.max(stop);
        if cursor >= hi - 0.0005 {
            return true;
        }
    }
    false
}

fn join_butts(runs: &[Run], ends: &mut [WallEnds], joined: &mut [[bool; 2]]) {
    for (i, source) in runs.iter().enumerate() {
        for end in 0..2 {
            if joined[i][end] {
                continue;
            }
            let point = source.point(source.end(end));
            let best = runs
                .iter()
                .enumerate()
                .filter(|&(j, target)| {
                    i != j
                        && cross(target.u, sub(point, target.a)).abs() <= target.half + MAX_GAP
                        && (-0.5..=target.span + 0.5).contains(&target.station(point))
                })
                .filter_map(|(j, _)| butt_end(source, end, j, runs, ends))
                .filter(|&(stations, _)| source.allows(end, stations))
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((stations, _)) = best {
                ends[i][end] = stations;
                joined[i][end] = true;
            }
        }
    }
}

pub(crate) fn wall_ends(
    walls: &[Wall],
    height: f64,
    openings: &[Vec<(&Opening, f64)>],
) -> Vec<WallEnds> {
    let runs: Vec<_> = walls
        .iter()
        .zip(openings)
        .map(|(w, cuts)| Run::new(w, height, cuts))
        .collect();
    let mut ends: Vec<_> = runs.iter().map(|w| [[0.0; 2], [w.span; 2]]).collect();
    let mut joined = vec![[false; 2]; runs.len()];
    join_butts(&runs, &mut ends, &mut joined);

    let mut pairs = Vec::new();
    for (index, a) in runs.iter().enumerate() {
        for (other, b) in runs.iter().enumerate().skip(index + 1) {
            if a.z
                .iter()
                .zip(b.z)
                .any(|(a, b)| (a - b).abs() > HEIGHT_TOLERANCE)
            {
                continue;
            }
            for i in 0..2 {
                for j in 0..2 {
                    if joined[index][i] || joined[other][j] {
                        continue;
                    }
                    let Some((stations, straight, score)) = join_pair(a, i, b, j) else {
                        continue;
                    };
                    if a.allows(i, stations[0]) && b.allows(j, stations[1]) {
                        pairs.push(Pair {
                            ends: [(index, i), (other, j)],
                            stations,
                            straight,
                            score,
                        });
                    }
                }
            }
        }
    }
    pairs.sort_by(|a, b| {
        b.straight
            .cmp(&a.straight)
            .then(a.score.total_cmp(&b.score))
    });
    for pair in pairs {
        if pair.ends.iter().any(|&(i, end)| joined[i][end]) {
            continue;
        }
        for ((i, end), stations) in pair.ends.into_iter().zip(pair.stations) {
            ends[i][end] = stations;
            joined[i][end] = true;
        }
    }
    join_butts(&runs, &mut ends, &mut joined);
    ends
}
