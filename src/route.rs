use crate::data::Spot;

const CELL: i32 = 4;
const TURN: f64 = 1.6;
const CENTER: f64 = 2.2;

#[derive(Clone)]
pub struct WalkGrid {
    pub cols: i32,
    pub rows: i32,
    pub w: i32,
    pub h: i32,
    walk: Vec<u8>,
    clear: Vec<u16>,
}

#[derive(Clone, Copy, Debug)]
pub struct Px {
    pub x: f32,
    pub y: f32,
}

pub fn grid_from(layout: &image::RgbaImage, upper: Option<&image::RgbaImage>) -> WalkGrid {
    let w = layout.width() as i32;
    let h = layout.height() as i32;
    let cols = w / CELL;
    let rows = h / CELL;
    if cols <= 0 || rows <= 0 {
        return WalkGrid { cols: 0, rows: 0, w, h, walk: Vec::new(), clear: Vec::new() };
    }
    let data = layout.as_raw();
    let upper_data = upper.filter(|img| img.width() == layout.width() && img.height() == layout.height()).map(|img| img.as_raw());
    let mut walk = vec![0u8; (cols * rows) as usize];
    let samples = (CELL * CELL) as f32;
    for cy in 0..rows {
        for cx in 0..cols {
            let mut lit = 0.0;
            let mut up = 0.0;
            for py in 0..CELL {
                let row = ((cy * CELL + py) * w) as usize;
                for px in 0..CELL {
                    let i = (row + (cx * CELL + px) as usize) * 4;
                    let r = data[i] as f32;
                    let g = data[i + 1] as f32;
                    let b = data[i + 2] as f32;
                    let lum = r * 0.299 + g * 0.587 + b * 0.114;
                    if lum >= 100.0 && r > b + 4.0 {
                        lit += 1.0;
                    }
                    if upper_data.map(|bytes| bytes[i] > 128).unwrap_or(false) {
                        up += 1.0;
                    }
                }
            }
            if lit / samples > 0.35 || up > 0.0 {
                walk[(cy * cols + cx) as usize] = 1;
            }
        }
    }
    let walk = close_gaps(cols, rows, &walk, 2);
    let clear = clearance(cols, rows, &walk);
    WalkGrid { cols, rows, w, h, walk, clear }
}

fn close_gaps(cols: i32, rows: i32, walk: &[u8], radius: i32) -> Vec<u8> {
    let mut current = walk.to_vec();
    for _ in 0..radius {
        let mut next = current.clone();
        for cy in 0..rows {
            for cx in 0..cols {
                let i = (cy * cols + cx) as usize;
                if current[i] == 1 {
                    continue;
                }
                let mut near = false;
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let x = cx + dx;
                        let y = cy + dy;
                        if x >= 0 && y >= 0 && x < cols && y < rows && current[(y * cols + x) as usize] == 1 {
                            near = true;
                        }
                    }
                }
                if near {
                    next[i] = 1;
                }
            }
        }
        current = next;
    }
    current
}

fn clearance(cols: i32, rows: i32, walk: &[u8]) -> Vec<u16> {
    let n = (cols * rows) as usize;
    let mut clear = vec![0u16; n];
    let mut queue = Vec::with_capacity(n);
    let mut seen = vec![0u8; n];
    for (i, cell) in walk.iter().enumerate() {
        if *cell == 0 {
            queue.push(i);
            seen[i] = 1;
        }
    }
    let mut head = 0;
    while head < queue.len() {
        let i = queue[head];
        head += 1;
        let x = (i as i32) % cols;
        let y = (i as i32) / cols;
        let next = clear[i].saturating_add(1);
        let neighbors = [
            if x > 0 { Some(i - 1) } else { None },
            if x + 1 < cols { Some(i + 1) } else { None },
            if y > 0 { Some(i - cols as usize) } else { None },
            if y + 1 < rows { Some(i + cols as usize) } else { None },
        ];
        for ni in neighbors.into_iter().flatten() {
            if seen[ni] != 0 || walk[ni] == 0 {
                continue;
            }
            seen[ni] = 1;
            clear[ni] = next;
            queue.push(ni);
        }
    }
    clear
}

fn snap(grid: &WalkGrid, spot: Spot) -> Option<(i32, i32)> {
    if grid.cols <= 0 {
        return None;
    }
    let cx = ((spot.x * grid.w as f64) / CELL as f64).floor() as i32;
    let cy = ((spot.y * grid.h as f64) / CELL as f64).floor() as i32;
    let cx = cx.clamp(0, grid.cols - 1);
    let cy = cy.clamp(0, grid.rows - 1);
    if grid.walk[(cy * grid.cols + cx) as usize] == 1 {
        return Some((cx, cy));
    }
    for r in 1..=28 {
        for dy in -r..=r {
            for dx in -r..=r {
                if (dx as i32).abs().max((dy as i32).abs()) != r {
                    continue;
                }
                let x = cx + dx;
                let y = cy + dy;
                if x < 0 || y < 0 || x >= grid.cols || y >= grid.rows {
                    continue;
                }
                if grid.walk[(y * grid.cols + x) as usize] == 1 {
                    return Some((x, y));
                }
            }
        }
    }
    None
}

fn astar(grid: &WalkGrid, start: (i32, i32), goal: (i32, i32)) -> Option<Vec<(i32, i32)>> {
    let cols = grid.cols;
    let rows = grid.rows;
    let states = (cols as usize) * (rows as usize) * 5;
    let mut gscore = vec![f64::INFINITY; states];
    let mut prev = vec![-1i32; states];
    let mut seen = vec![0u8; states];
    let start_state = ((start.1 * cols + start.0) as usize) * 5 + 4;
    gscore[start_state] = 0.0;
    let mut open: Vec<(f64, usize)> = Vec::new();
    let push = |open: &mut Vec<(f64, usize)>, score: f64, state: usize| {
        open.push((score, state));
        let mut n = open.len() - 1;
        while n > 0 {
            let parent = (n - 1) >> 1;
            if open[parent].0 <= open[n].0 {
                break;
            }
            open.swap(parent, n);
            n = parent;
        }
    };
    let pop = |open: &mut Vec<(f64, usize)>| -> usize {
        let state = open[0].1;
        let last = open.pop().unwrap();
        if !open.is_empty() {
            open[0] = last;
            let mut n = 0;
            loop {
                let left = n * 2 + 1;
                let right = left + 1;
                let mut smallest = n;
                if left < open.len() && open[left].0 < open[smallest].0 {
                    smallest = left;
                }
                if right < open.len() && open[right].0 < open[smallest].0 {
                    smallest = right;
                }
                if smallest == n {
                    break;
                }
                open.swap(smallest, n);
                n = smallest;
            }
        }
        state
    };
    let h0 = (start.0 - goal.0).abs() + (start.1 - goal.1).abs();
    push(&mut open, h0 as f64, start_state);
    let goal_cell = (goal.1 * cols + goal.0) as usize;
    const DIRS: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
    while !open.is_empty() {
        let state = pop(&mut open);
        if seen[state] == 1 {
            continue;
        }
        seen[state] = 1;
        let cell = state / 5;
        if cell == goal_cell {
            let mut path = Vec::new();
            let mut cur = state as i32;
            while cur != -1 {
                let c = cur as usize / 5;
                path.push(((c as i32) % cols, (c as i32) / cols));
                cur = prev[cur as usize];
            }
            path.reverse();
            return Some(path);
        }
        let x = (cell as i32) % cols;
        let y = (cell as i32) / cols;
        let dir = state % 5;
        let base = gscore[state];
        for nd in 0..4 {
            let nx = x + DIRS[nd].0;
            let ny = y + DIRS[nd].1;
            if nx < 0 || ny < 0 || nx >= cols || ny >= rows {
                continue;
            }
            let ni = (ny * cols + nx) as usize;
            if grid.walk[ni] == 0 {
                continue;
            }
            let mut cost = 1.0 + CENTER / (grid.clear[ni].max(1) as f64);
            if dir != 4 && nd != dir {
                cost += TURN;
            }
            let ng = base + cost;
            let nstate = ni * 5 + nd;
            if ng >= gscore[nstate] {
                continue;
            }
            gscore[nstate] = ng;
            prev[nstate] = state as i32;
            let score = ng + (nx - goal.0).abs() as f64 + (ny - goal.1).abs() as f64;
            push(&mut open, score, nstate);
        }
    }
    None
}

fn on_floor(grid: &WalkGrid, x: f32, y: f32) -> bool {
    let cx = (x / CELL as f32).floor() as i32;
    let cy = (y / CELL as f32).floor() as i32;
    cx >= 0 && cy >= 0 && cx < grid.cols && cy < grid.rows && grid.walk[(cy * grid.cols + cx) as usize] == 1
}

fn segment_on_floor(grid: &WalkGrid, a: Px, b: Px) -> bool {
    let steps = (b.x - a.x).abs().max((b.y - a.y).abs()).max(1.0) as i32;
    for k in 0..=steps {
        let t = k as f32 / steps as f32;
        let x = a.x + (b.x - a.x) * t;
        let y = a.y + (b.y - a.y) * t;
        if !on_floor(grid, x.round(), y.round()) {
            return false;
        }
    }
    true
}

pub fn route_pixels(grid: &WalkGrid, from: Spot, to: Spot) -> Option<Vec<Px>> {
    if grid.cols <= 0 {
        return None;
    }
    let start = snap(grid, from)?;
    let goal = snap(grid, to)?;
    let cells = astar(grid, start, goal)?;
    if cells.is_empty() {
        return None;
    }
    let mut slim = vec![cells[0]];
    for i in 1..cells.len().saturating_sub(1) {
        let a = slim[slim.len() - 1];
        let b = cells[i];
        let c = cells[i + 1];
        if (b.0 - a.0) * (c.1 - b.1) != (b.1 - a.1) * (c.0 - b.0) {
            slim.push(b);
        }
    }
    slim.push(*cells.last().unwrap());
    let half = CELL as f32 / 2.0;
    let mut pts: Vec<Px> = slim
        .into_iter()
        .map(|(x, y)| Px { x: x as f32 * CELL as f32 + half, y: y as f32 * CELL as f32 + half })
        .collect();
    let door = Px { x: (from.x * grid.w as f64) as f32, y: (from.y * grid.h as f64) as f32 };
    let end = Px { x: (to.x * grid.w as f64) as f32, y: (to.y * grid.h as f64) as f32 };
    if segment_on_floor(grid, door, pts[0]) {
        pts.insert(0, door);
    }
    if segment_on_floor(grid, *pts.last().unwrap(), end) {
        pts.push(end);
    }
    Some(pts)
}

fn path_len(path: &[Px]) -> f32 {
    path.windows(2).map(|p| (p[1].x - p[0].x).hypot(p[1].y - p[0].y)).sum()
}

/// Shortest walk from `start` through every stop, in any order, in map pixels; and whether some
/// leg had no path on the map and was counted as a straight line.
pub fn tour_len(grid: &WalkGrid, start: Spot, stops: &[Spot]) -> (f32, bool) {
    let spots: Vec<Spot> = std::iter::once(start).chain(stops.iter().copied()).collect();
    let n = spots.len();
    let mut guessed = false;
    let mut leg = vec![vec![0f32; n]; n];
    for i in 0..n {
        for j in i + 1..n {
            let (a, b) = (spots[i], spots[j]);
            let len = match route_pixels(grid, a, b).or_else(|| route_pixels(grid, b, a)) {
                Some(path) => path_len(&path),
                None => {
                    guessed = true;
                    (((b.x - a.x) * grid.w as f64).hypot((b.y - a.y) * grid.h as f64)) as f32
                }
            };
            (leg[i][j], leg[j][i]) = (len, len);
        }
    }
    // A run has at most a few key rooms, so every order is tried.
    fn best(leg: &[Vec<f32>], at: usize, left: &mut Vec<usize>) -> f32 {
        if left.is_empty() { return 0.0; }
        let mut low = f32::MAX;
        for k in 0..left.len() {
            let next = left.remove(k);
            low = low.min(leg[at][next] + best(leg, next, left));
            left.insert(k, next);
        }
        low
    }
    (best(&leg, 0, &mut (1..n).collect()), guessed)
}

/// Which entrance gives the shorter walk through every key room.
pub fn best_door(grid: &WalkGrid, dungeon: &crate::data::Dungeon) -> crate::data::DoorPick {
    use crate::data::NearDoor;
    let (yellow, a) = tour_len(grid, dungeon.orange, &dungeon.keys);
    let (blue, b) = tour_len(grid, dungeon.door, &dungeon.keys);
    // `<=`: two empty walks are a tie too.
    let door = if (yellow - blue).abs() <= 0.05 * yellow.min(blue) {
        None
    } else if blue < yellow {
        Some(NearDoor::Blue)
    } else {
        Some(NearDoor::Yellow)
    };
    crate::data::DoorPick { door, yellow, blue, guessed: a || b }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tour_tries_every_order() {
        // Open floor: from the left edge, visiting the far stop first would double back.
        let floor = image::RgbaImage::from_pixel(400, 40, image::Rgba([200, 180, 150, 255]));
        let grid = grid_from(&floor, None);
        let at = |x: f64| Spot { x, y: 0.5 };
        let (len, guessed) = tour_len(&grid, at(0.05), &[at(0.9), at(0.5)]);
        assert!(!guessed);
        assert!(len > 300.0 && len < 360.0, "{len}");
    }

    /// Prints the pick for every map: cargo test best_door_for_every_map -- --ignored --nocapture
    #[test]
    #[ignore]
    fn best_door_for_every_map() {
        for dungeon in &crate::data::load_dungeons() {
            let path = format!("{}/{}", env!("CARGO_MANIFEST_DIR"), dungeon.src.trim_start_matches(['/', '\\']));
            let layout = image::open(&path).unwrap().to_rgba8();
            let upper = image::open(path.replace("layout-", "upper-")).ok().map(|i| i.to_rgba8());
            let grid = grid_from(&layout, upper.as_ref());
            let start = std::time::Instant::now();
            let pick = best_door(&grid, dungeon);
            println!("{}\t{:?}\tyellow {:.0}\tblue {:.0}\tguessed {}\t{:?}", dungeon.layout, pick.door, pick.yellow, pick.blue, pick.guessed, start.elapsed());
        }
    }

    #[test]
    fn real_layout_reaches_a_key() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/maps/layout-32.png");
        if !std::path::Path::new(path).exists() {
            return;
        }
        let layout = image::open(path).unwrap().to_rgba8();
        let upper = image::open(concat!(env!("CARGO_MANIFEST_DIR"), "/maps/upper-32.png")).ok().map(|img| img.to_rgba8());
        let grid = grid_from(&layout, upper.as_ref());
        assert!(grid.walk.iter().any(|cell| *cell == 1));
        let from = crate::data::Spot { x: 0.2765, y: 0.4341 };
        let to = crate::data::Spot { x: 0.071, y: 0.5278 };
        let route = route_pixels(&grid, from, to).expect("route");
        assert!(route.len() > 3);
    }

    #[test]
    fn corridor_does_not_cross_grey() {
        let w = 80u32;
        let h = 40u32;
        let mut img = image::RgbaImage::from_pixel(w, h, image::Rgba([30, 30, 32, 255]));
        for y in 16..24 {
            for x in 4..76 {
                img.put_pixel(x, y, image::Rgba([210, 180, 120, 255]));
            }
        }
        let grid = grid_from(&img, None);
        assert!(grid.cols > 0);
        let from = Spot { x: 8.0 / w as f64, y: 20.0 / h as f64 };
        let to = Spot { x: 70.0 / w as f64, y: 20.0 / h as f64 };
        let path = route_pixels(&grid, from, to).expect("path");
        assert!(path.len() >= 2);
        for point in &path {
            assert!(on_floor(&grid, point.x, point.y), "path left the floor at {point:?}");
        }
    }

    #[test]
    fn every_key_and_egg_is_reachable() {
        let all = crate::data::load_dungeons();
        if !std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/maps/layout-32.png")).exists() {
            return;
        }
        let mut failed = Vec::new();
        for dungeon in &all {
            for spot in dungeon.keys.iter().chain(dungeon.eggs.iter()) {
                if !(0.0..=1.0).contains(&spot.x) || !(0.0..=1.0).contains(&spot.y) {
                    failed.push(format!("layout {} spot out of range", dungeon.layout));
                }
            }
            let rel = dungeon.src.trim_start_matches(['/', '\\']);
            let path = format!("{}/{rel}", env!("CARGO_MANIFEST_DIR"));
            if !std::path::Path::new(&path).exists() {
                failed.push(format!("missing {path}"));
                continue;
            }
            let layout = image::open(&path).unwrap().to_rgba8();
            let upper_path = path.replace("layout-", "upper-");
            let upper = image::open(&upper_path).ok().map(|img| img.to_rgba8());
            let grid = grid_from(&layout, upper.as_ref());
            for (index, spot) in dungeon.keys.iter().enumerate() {
                if route_pixels(&grid, dungeon.orange, *spot).is_none() {
                    failed.push(format!("layout {} key {index}", dungeon.layout));
                }
            }
            for (index, spot) in dungeon.eggs.iter().enumerate() {
                if route_pixels(&grid, dungeon.orange, *spot).is_none() {
                    failed.push(format!("layout {} egg {index}", dungeon.layout));
                }
            }
        }
        // shortcut: each Caves layout has two key rooms (each with a nest) drawn with no corridor in; the game reaches
        // them through tide passages the map image does not show. Pinned so any other unreachable spot still fails.
        // Upgrade when those passages are drawn into the maps (then this list should go empty).
        let pocket: [(u32, [usize; 2], [usize; 2]); 10] = [
            (71, [1, 2], [4, 5]), (72, [1, 2], [4, 5]), (73, [1, 2], [2, 3]), (74, [1, 2], [1, 2]), (75, [1, 2], [5, 6]),
            (76, [0, 1], [0, 2]), (77, [1, 2], [2, 3]), (78, [1, 2], [2, 3]), (79, [1, 2], [2, 3]), (80, [1, 2], [1, 2]),
        ];
        let expected: Vec<String> = pocket
            .iter()
            .flat_map(|(layout, keys, eggs)| {
                keys.iter().map(move |k| format!("layout {layout} key {k}")).chain(eggs.iter().map(move |e| format!("layout {layout} egg {e}")))
            })
            .collect();
        assert_eq!(failed, expected);
    }
}
