//! Finds entities by their distance from a point.

use std::ops::Range;

use engine_core::Entity;

pub(crate) const MAX_DIMENSIONS: usize = 3;

/// Unused dimensions are 0.
pub(crate) type Position = [f64; MAX_DIMENSIONS];

/// The positions of entities, as they were when this was made.
///
/// This is a k-d tree in one list. The middle of a range is the root of a
/// subtree, and splits the range by one coordinate: those before it have a lower
/// or the same one, and those after it a higher or the same one.
pub(crate) struct Points {
    dimensions: usize,
    nodes: Vec<Node>,
    /// Every entity, grouped by node, in id order within one.
    entities: Vec<Entity>,
}

/// A place with at least one entity. If each entity had a node, a search near
/// many in the same place would have to look at all of them.
struct Node {
    position: Position,
    /// In `Points::entities`.
    entities: Range<usize>,
}

/// What a search looks for.
struct Search<'a> {
    center: Position,
    steps: &'a mut usize,
}

impl Points {
    /// Leaves out positions that are not finite.
    pub(crate) fn new(mut points: Vec<(Position, Entity)>, dimensions: usize) -> Points {
        points.retain(|(p, _)| p.iter().all(|x| x.is_finite()));
        for x in points.iter_mut().flat_map(|(p, _)| p) {
            // Turns -0.0 into 0.0, which is the same place.
            *x += 0.0;
        }
        points.sort_unstable_by(|(p, a), (q, b)| {
            let by = |i: usize| p[i].total_cmp(&q[i]);
            by(0).then(by(1)).then(by(2)).then(a.cmp(b))
        });
        let mut nodes: Vec<Node> = Vec::with_capacity(points.len());
        for (i, (position, _)) in points.iter().enumerate() {
            match nodes.last_mut() {
                Some(node) if node.position == *position => node.entities.end = i + 1,
                _ => nodes.push(Node {
                    position: *position,
                    entities: i..i + 1,
                }),
            }
        }
        split(&mut nodes, 0, dimensions);
        Points {
            dimensions,
            nodes,
            entities: points.into_iter().map(|(_, e)| e).collect(),
        }
    }

    /// Entities at most `radius` from `center`, in id order. Adds how much
    /// work this was to `steps`: the places looked at and the entities found.
    pub(crate) fn within(&self, center: Position, radius: f64, steps: &mut usize) -> Vec<Entity> {
        let mut found = Vec::new();
        self.search(center, radius, steps, |_, node| {
            found.extend_from_slice(&self.entities[node.entities.clone()]);
            radius
        });
        found.sort_unstable();
        *steps += found.len();
        found
    }

    /// The nearest entity other than `except`, at most `radius` from `center`.
    /// The lowest id wins a tie. Counts `steps` like `within`.
    pub(crate) fn nearest(
        &self,
        center: Position,
        radius: f64,
        except: Entity,
        steps: &mut usize,
    ) -> Option<Entity> {
        let mut best = None;
        self.search(center, radius, steps, |distance, node| {
            let mut entities = self.entities[node.entities.clone()].iter();
            if let Some(&e) = entities.find(|&&e| e != except) {
                if best.is_none_or(|(d, b)| distance < d || distance == d && e < b) {
                    best = Some((distance, e));
                }
            }
            best.map_or(radius, |(d, _)| d)
        });
        best.map(|(_, e)| e)
    }

    /// Calls `found` with each node within reach and its distance. That returns
    /// the reach for the rest of the search.
    fn search(
        &self,
        center: Position,
        radius: f64,
        steps: &mut usize,
        mut found: impl FnMut(f64, &Node) -> f64,
    ) {
        // Also false for NaN.
        if radius >= 0.0 && center.iter().all(|x| x.is_finite()) {
            let mut search = Search { center, steps };
            self.visit(&self.nodes, 0, radius, &mut search, &mut found);
        }
    }

    /// Searches a subtree and returns the reach that is left.
    fn visit(
        &self,
        nodes: &[Node],
        axis: usize,
        mut reach: f64,
        search: &mut Search,
        found: &mut impl FnMut(f64, &Node) -> f64,
    ) -> f64 {
        let middle = nodes.len() / 2;
        let Some(node) = nodes.get(middle) else {
            return reach;
        };
        *search.steps += 1;
        let distance = distance(&search.center, &node.position);
        if distance <= reach {
            reach = found(distance, node);
        }
        let (before, after) = (&nodes[..middle], &nodes[middle + 1..]);
        let offset = search.center[axis] - node.position[axis];
        let (near, far) = if offset < 0.0 {
            (before, after)
        } else {
            (after, before)
        };
        let next = (axis + 1) % self.dimensions;
        reach = self.visit(near, next, reach, search, found);
        // At the same distance there can still be a lower id.
        if offset.abs() <= reach {
            reach = self.visit(far, next, reach, search, found);
        }
        reach
    }
}

/// Puts the nodes into the order of the tree.
fn split(nodes: &mut [Node], axis: usize, dimensions: usize) {
    if nodes.len() < 2 {
        return;
    }
    let middle = nodes.len() / 2;
    let order = |a: &Node, b: &Node| a.position[axis].total_cmp(&b.position[axis]);
    let (before, _, after) = nodes.select_nth_unstable_by(middle, order);
    let next = (axis + 1) % dimensions;
    split(before, next, dimensions);
    split(after, next, dimensions);
}

/// Never less than the distance along one axis, which `visit` relies on.
fn distance(a: &Position, b: &Position) -> f64 {
    let offsets = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let length = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let largest = offsets.iter().fold(0.0, |m: f64, x| m.max(x.abs()));
    // The squares of others would be rounded to zero or infinity.
    if (1e-140..1e140).contains(&largest) || largest == 0.0 || largest.is_infinite() {
        length(offsets).max(largest)
    } else {
        largest * length(offsets.map(|x| x / largest))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_core::World;

    /// A fixed-seed generator, so failures repeat.
    struct Lcg(u64);

    impl Lcg {
        fn below(&mut self, n: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (self.0 >> 32) as usize % n
        }

        /// Whole numbers are close together, so that many distances are equal.
        fn coordinate(&mut self, whole: bool) -> f64 {
            if whole {
                self.below(10) as f64
            } else {
                self.below(1_000_000) as f64 / 1e5
            }
        }

        fn point(&mut self, whole: bool, dimensions: usize) -> [f64; 3] {
            let mut point = [0.0; 3];
            for x in &mut point[..dimensions] {
                *x = self.coordinate(whole);
            }
            point
        }
    }

    fn entities(n: usize) -> Vec<Entity> {
        let mut w = World::new();
        (0..n).map(|_| w.spawn()).collect()
    }

    /// One point for each entity, in a line.
    fn line(xs: &[f64]) -> (Points, Vec<Entity>) {
        let ids = entities(xs.len());
        let points = xs.iter().zip(&ids).map(|(&x, &e)| ([x, 0.0, 0.0], e));
        (Points::new(points.collect(), 1), ids)
    }

    #[test]
    fn finds_the_same_as_a_full_search() {
        let mut random = Lcg(7);
        let ids = entities(300);
        for round in 0..600 {
            let dimensions = 1 + round % 3;
            let whole = round % 2 == 0;
            let n = random.below(ids.len() + 1);
            let mut all: Vec<([f64; 3], Entity)> = Vec::new();
            for &e in &ids[..n] {
                all.push((random.point(whole, dimensions), e));
            }
            for i in (1..n).rev() {
                all.swap(i, random.below(i + 1));
            }
            let points = Points::new(all.clone(), dimensions);
            for _ in 0..10 {
                let center = random.point(whole, dimensions);
                let radius = random.coordinate(whole) / 2.0;
                let except = ids[random.below(ids.len())];
                let distance = |p: &[f64; 3]| {
                    let squares = p.iter().zip(center).map(|(a, b)| (a - b) * (a - b));
                    squares.sum::<f64>()
                };
                let inside = all.iter().filter(|(p, _)| distance(p) <= radius * radius);
                let mut within: Vec<Entity> = inside.clone().map(|p| p.1).collect();
                within.sort();
                assert_eq!(points.within(center, radius, &mut 0), within);
                let others = inside.filter(|p| p.1 != except);
                let nearest = others.min_by(|a, b| {
                    let order = distance(&a.0).total_cmp(&distance(&b.0));
                    order.then(a.1.cmp(&b.1))
                });
                let found = points.nearest(center, radius, except, &mut 0);
                assert_eq!(found, nearest.map(|p| p.1));
            }
        }
    }

    #[test]
    fn strange_numbers() {
        let (nan, inf) = (f64::NAN, f64::INFINITY);
        let (points, e) = line(&[nan, 1.0, inf, -inf, 1e200, -1e200, -0.0]);
        assert_eq!(points.entities.len(), 4);
        let within = |x: f64, radius| points.within([x, 0.0, 0.0], radius, &mut 0);
        assert_eq!(within(0.0, -1.0), []);
        assert_eq!(within(0.0, nan), []);
        assert_eq!(within(nan, inf), []);
        assert_eq!(within(inf, inf), []);
        assert_eq!(within(0.0, inf), [e[1], e[4], e[5], e[6]]);
        assert_eq!(within(0.0, 0.0), [e[6]]);
        assert_eq!(within(1.0, 0.0), [e[1]]);
        assert_eq!(within(-1e200, 1.0), [e[5]]);
        assert_eq!(within(-1e200, 1.5e200), [e[1], e[5], e[6]]);
        let nearest = |x: f64, radius| points.nearest([x, 0.0, 0.0], radius, e[0], &mut 0);
        assert_eq!(nearest(9e199, inf), Some(e[4]));
        assert_eq!(nearest(0.2, nan), None);
        assert_eq!(nearest(nan, inf), None);
        assert_eq!(nearest(5.0, 1.0), None);
    }

    #[test]
    fn nearest_skips_itself() {
        let (points, e) = line(&[2.0]);
        assert_eq!(points.nearest([2.0, 0.0, 0.0], 9.0, e[0], &mut 0), None);
        // The lowest id wins, but for the entity itself.
        let (points, e) = line(&[2.0, 2.0, 2.0]);
        let nearest = |except| points.nearest([2.0, 0.0, 0.0], 9.0, except, &mut 0);
        assert_eq!([e[0], e[1]].map(nearest), [Some(e[1]), Some(e[0])]);
    }

    #[test]
    fn looks_at_few_points() {
        let ids = entities(10_000);
        let grid = ids.iter().enumerate();
        let grid = grid.map(|(i, &e)| ([(i % 100) as f64, (i / 100) as f64, 0.0], e));
        let same = ids.iter().map(|&e| ([5.0, 5.0, 0.0], e));
        let (grid, same) = (
            Points::new(grid.collect(), 2),
            Points::new(same.collect(), 2),
        );
        let center = [40.3, 60.4, 0.0];
        let mut steps = 0;
        assert!(grid
            .nearest(center, f64::INFINITY, ids[0], &mut steps)
            .is_some());
        assert!(steps < 200, "{steps}");
        steps = 0;
        assert_eq!(same.within(center, 1.0, &mut steps), []);
        assert!(steps < 200, "{steps}");
        // Copying what was found is work too.
        steps = 0;
        assert_eq!(same.within([5.0; 3], 9.0, &mut steps).len(), 10_000);
        assert!(steps >= 10_000, "{steps}");
        // Many entities can start at the same place.
        for center in [center, [5.0, 5.0, 0.0]] {
            steps = 0;
            let nearest = same.nearest(center, f64::INFINITY, ids[0], &mut steps);
            assert_eq!(nearest, Some(ids[1]));
            assert!(steps < 200, "{steps}");
        }
    }
}
