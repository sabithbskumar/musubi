//! Interactive force-directed graph of notes and their links.
//! Repulsion uses a spatial hash, so each step is ~O(n) instead of O(n²).

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use egui::{Align2, Color32, FontId, Mesh, Pos2, Sense, Stroke, Ui, Vec2, pos2, vec2};

use crate::theme::{Theme, mix, with_alpha};
use crate::vault::Vault;

struct Node {
    rel: String,
    name: String,
    pos: Vec2,
    vel: Vec2,
    degree: usize,
}

#[derive(Default)]
pub struct Graph {
    nodes: Vec<Node>,
    edges: Vec<(usize, usize)>,
    index: HashMap<String, usize>,
    revision: u64,
    pan: Vec2,
    zoom: f32,
    pub(crate) heat: f32,
    dragging: Option<usize>,
    pub show_orphans: bool,
    initialized: bool,
    /// Keep the whole graph in view until the user pans or zooms.
    auto_fit: bool,
    /// The links' meshes, plain and highlighted, while the layout rests, with the key of the
    /// view they were made for.
    edge_meshes: Option<(u64, Arc<Mesh>, Arc<Mesh>)>,
}

const IDEAL: f32 = 60.0;

impl Graph {
    pub fn new() -> Self {
        Graph { zoom: 1.0, show_orphans: true, auto_fit: true, ..Default::default() }
    }

    fn sync(&mut self, vault: &Vault) {
        if self.initialized && self.revision == vault.revision {
            return;
        }
        let old: HashMap<String, Vec2> = self.nodes.iter().map(|n| (n.rel.clone(), n.pos)).collect();
        self.nodes.clear();
        self.index.clear();
        self.edges.clear();
        for (i, n) in vault.notes.values().enumerate() {
            // Deterministic spiral seed for new nodes so the layout is stable.
            let a = i as f32 * 2.399_963;
            let r = 12.0 * (i as f32).sqrt();
            let pos = old.get(&n.rel).copied().unwrap_or(vec2(a.cos() * r, a.sin() * r));
            self.index.insert(n.rel.clone(), self.nodes.len());
            self.nodes.push(Node { rel: n.rel.clone(), name: n.name.clone(), pos, vel: Vec2::ZERO, degree: 0 });
        }
        for n in vault.notes.values() {
            let a = self.index[&n.rel];
            for (_, target) in vault.outgoing(&n.rel) {
                if let Some(t) = target
                    && let Some(&b) = self.index.get(&t)
                    && a != b
                {
                    self.edges.push((a.min(b), a.max(b)));
                }
            }
        }
        self.edges.sort_unstable();
        self.edges.dedup();
        for &(a, b) in &self.edges {
            self.nodes[a].degree += 1;
            self.nodes[b].degree += 1;
        }
        self.revision = vault.revision;
        self.heat = 1.0;
        self.initialized = true;
    }

    fn step(&mut self) {
        let n = self.nodes.len();
        if n == 0 {
            return;
        }
        let mut force = vec![Vec2::ZERO; n];
        let cell = IDEAL * 2.5;
        // Spatial grid as a sorted list of (cell, node): no allocation per cell, and each cell's
        // nodes sit together in memory.
        let pos: Vec<Vec2> = self.nodes.iter().map(|n| n.pos).collect();
        let key = |cx: i32, cy: i32| ((cx as i64) << 32) | (cy as u32 as i64);
        let cell_of = |p: Vec2| ((p.x / cell).floor() as i32, (p.y / cell).floor() as i32);
        let mut grid: Vec<(i64, u32)> = pos
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let (cx, cy) = cell_of(*p);
                (key(cx, cy), i as u32)
            })
            .collect();
        grid.sort_unstable();
        let range = |k: i64| {
            let start = grid.partition_point(|e| e.0 < k);
            let end = start + grid[start..].partition_point(|e| e.0 == k);
            start..end
        };
        // Cells are split between threads, each adding into its own forces; summed after.
        let repel = |cells: std::ops::Range<usize>| {
            let mut force = vec![Vec2::ZERO; n];
            let mut at = cells.start;
            while at < cells.end {
                let k = grid[at].0;
                let members = at..at + grid[at..].partition_point(|e| e.0 == k);
                at = members.end;
                let (cx, cy) = ((k >> 32) as i32, k as i32);
                for dx in -1..=1 {
                    for dy in -1..=1 {
                        let other = if dx == 0 && dy == 0 { members.clone() } else { range(key(cx + dx, cy + dy)) };
                        for &(_, i) in &grid[members.clone()] {
                            let i = i as usize;
                            for &(_, j) in &grid[other.clone()] {
                                let j = j as usize;
                                if j <= i {
                                    continue;
                                }
                                let mut d = pos[i] - pos[j];
                                let mut dist2 = d.length_sq();
                                if dist2 < 0.01 {
                                    d = vec2((i as f32).sin(), (j as f32).cos());
                                    dist2 = 1.0;
                                }
                                if dist2 > cell * cell {
                                    continue;
                                }
                                let f = d * (IDEAL * IDEAL / dist2).min(200.0 / dist2.sqrt());
                                force[i] += f;
                                force[j] -= f;
                            }
                        }
                    }
                }
            }
            force
        };
        let threads = if n < 1000 { 1 } else { std::thread::available_parallelism().map_or(1, |t| t.get()).min(8) };
        // Split points, moved forward to the start of a cell so no cell is shared.
        let mut bounds: Vec<usize> = (0..=threads).map(|t| t * grid.len() / threads).collect();
        for b in bounds.iter_mut().skip(1) {
            while *b < grid.len() && *b > 0 && grid[*b].0 == grid[*b - 1].0 {
                *b += 1;
            }
        }
        if threads == 1 {
            force = repel(0..grid.len());
        } else {
            let parts: Vec<Vec<Vec2>> = std::thread::scope(|sc| {
                let handles: Vec<_> = bounds
                    .windows(2)
                    .filter(|w| w[0] < w[1])
                    .map(|w| {
                        sc.spawn({
                            let repel = &repel;
                            let r = w[0]..w[1];
                            move || repel(r)
                        })
                    })
                    .collect();
                handles.into_iter().map(|h| h.join().unwrap_or_default()).collect()
            });
            for part in parts {
                for (f, p) in force.iter_mut().zip(part) {
                    *f += p;
                }
            }
        }
        for &(a, b) in &self.edges {
            let d = self.nodes[b].pos - self.nodes[a].pos;
            let dist = d.length().max(0.01);
            let f = d / dist * (dist - IDEAL) * 0.08;
            force[a] += f;
            force[b] -= f;
        }
        let mut energy = 0.0;
        for (i, node) in self.nodes.iter_mut().enumerate() {
            // Gravity: orphans drift less far out, linked clusters stay centered.
            force[i] -= node.pos * if node.degree == 0 { 0.012 } else { 0.006 };
            if Some(i) == self.dragging {
                node.vel = Vec2::ZERO;
                continue;
            }
            node.vel = (node.vel + force[i] * 0.05) * 0.82 * (self.heat * 2.0).min(1.0);
            let max = 25.0;
            if node.vel.length() > max {
                node.vel = node.vel.normalized() * max;
            }
            node.pos += node.vel;
            energy += node.vel.length_sq();
        }
        let avg = energy / n as f32;
        // Cool down; stop entirely once settled or after the cooling budget runs out.
        self.heat *= 0.99;
        if self.heat < 0.02 || (avg < 0.001 && self.dragging.is_none()) {
            self.heat = 0.0;
        }
    }

    /// Draws the graph. Returns a note to open if one was clicked.
    pub fn ui(&mut self, ui: &mut Ui, vault: &Vault, theme: &Theme, current: Option<&str>) -> Option<String> {
        self.sync(vault);
        let (resp, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
        let rect = resp.rect;
        painter.rect_filled(rect, 0.0, theme.bg);
        let center = rect.center().to_vec2() + self.pan;
        let from_screen = |p: Pos2, zoom: f32| -> Vec2 { (p.to_vec2() - center) / zoom };

        // Zoom around the pointer.
        if resp.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y + (i.zoom_delta() - 1.0) * 200.0);
            if scroll != 0.0
                && let Some(p) = resp.hover_pos()
            {
                let before = from_screen(p, self.zoom);
                self.zoom = (self.zoom * (1.0 + scroll * 0.002)).clamp(0.02, 6.0);
                self.auto_fit = false;
                let after = before * self.zoom + center;
                self.pan += p.to_vec2() - after;
            }
        }

        let hover = resp.hover_pos().and_then(|p| self.hit(from_screen(p, self.zoom), 10.0 / self.zoom));

        if resp.drag_started() {
            self.dragging = resp.interact_pointer_pos().and_then(|p| self.hit(from_screen(p, self.zoom), 10.0 / self.zoom));
        }
        if resp.dragged() {
            if let Some(i) = self.dragging {
                if let Some(p) = resp.interact_pointer_pos() {
                    self.nodes[i].pos = from_screen(p, self.zoom);
                    self.heat = self.heat.max(0.3);
                }
            } else {
                self.pan += resp.drag_delta();
                self.auto_fit = false;
            }
        }
        if resp.drag_stopped() {
            self.dragging = None;
        }

        // Simulate a few steps per frame while the layout is still settling.
        if self.heat > 0.0 {
            let steps = if self.nodes.len() > 3000 { 1 } else { 3 };
            for _ in 0..steps {
                self.step();
            }
            ui.ctx().request_repaint();
        }

        if self.auto_fit && !self.nodes.is_empty() {
            let mut min = Vec2::splat(f32::MAX);
            let mut max = Vec2::splat(f32::MIN);
            for n in self.nodes.iter().filter(|n| self.show_orphans || n.degree > 0) {
                min = min.min(n.pos);
                max = max.max(n.pos);
            }
            if min.x <= max.x {
                let size = (max - min).max(Vec2::splat(1.0));
                let zoom = ((rect.width() - 80.0) / size.x).min((rect.height() - 80.0) / size.y).clamp(0.02, 2.0);
                self.zoom = zoom;
                self.pan = -(min + max) / 2.0 * zoom;
            }
        }
        let center = rect.center().to_vec2() + self.pan;
        let to_screen = |p: Vec2| -> Pos2 { (p * self.zoom + center).to_pos2() };
        let focus = hover.or_else(|| current.and_then(|c| self.index.get(c).copied()));
        let neighbors: Vec<usize> = focus
            .map(|f| {
                self.edges
                    .iter()
                    .filter_map(|&(a, b)| {
                        if a == f {
                            Some(b)
                        } else if b == f {
                            Some(a)
                        } else {
                            None
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        let visible = rect.expand(40.0);

        let edge_color = theme.faint.linear_multiply(0.55);
        let edge_hi = theme.accent.linear_multiply(0.9);
        // Thousands of links and nodes go into two meshes rather than one shape each: tessellating
        // them one by one took ~100 ms a frame in a 5000-note vault.
        let feather = 1.0 / ui.ctx().pixels_per_point();
        let radius = |i: usize| (3.5 + (self.nodes[i].degree as f32).sqrt() * 1.6).min(14.0) * self.zoom.sqrt().clamp(0.5, 2.0);
        // Once the layout rests, the links only change with the view or the highlighted node, so
        // moving the pointer over the graph reuses them.
        let still = self.heat == 0.0 && self.dragging.is_none();
        let mut kh = std::hash::DefaultHasher::new();
        (
            self.zoom.to_bits(),
            self.pan.x.to_bits(),
            self.pan.y.to_bits(),
            rect.min.x.to_bits(),
            rect.min.y.to_bits(),
            rect.max.x.to_bits(),
            rect.max.y.to_bits(),
        )
            .hash(&mut kh);
        (focus, self.revision, edge_color, edge_hi, feather.to_bits()).hash(&mut kh);
        let key = kh.finish();
        let cached = self.edge_meshes.as_ref().filter(|(k, ..)| still && *k == key).map(|(_, e, l)| (e.clone(), l.clone()));
        let (edges, lit) = cached.unwrap_or_else(|| {
            let mut edges = Mesh::default();
            edges.reserve_vertices(self.edges.len() * 6);
            edges.reserve_triangles(self.edges.len() * 4);
            let mut lit = Mesh::default();
            for &(a, b) in &self.edges {
                let pa = to_screen(self.nodes[a].pos);
                let pb = to_screen(self.nodes[b].pos);
                if !visible.contains(pa) && !visible.contains(pb) {
                    continue;
                }
                // Hidden under the two nodes' circles.
                if (pb - pa).length_sq() <= (radius(a) + radius(b)).powi(2) {
                    continue;
                }
                if focus.is_some_and(|f| f == a || f == b) {
                    line_into(&mut lit, pa, pb, 1.5, edge_hi, feather);
                } else {
                    line_into(&mut edges, pa, pb, 1.0, edge_color, feather);
                }
            }
            (Arc::new(edges), Arc::new(lit))
        });
        self.edge_meshes = still.then(|| (key, edges.clone(), lit.clone()));
        painter.add(egui::Shape::Mesh(edges));
        painter.add(egui::Shape::Mesh(lit));

        let dim = hover.is_some();
        let label_zoom = if self.nodes.len() > 300 { 1.4 } else { 0.6 };
        let fade = ((self.zoom - label_zoom * 0.75) / (label_zoom * 0.25)).clamp(0.0, 1.0);
        let mut discs = Mesh::default();
        let mut colors: HashMap<&str, Color32> = HashMap::new();
        for (i, node) in self.nodes.iter().enumerate() {
            if node.degree == 0 && !self.show_orphans {
                continue;
            }
            let p = to_screen(node.pos);
            if !visible.contains(p) {
                continue;
            }
            let r = radius(i);
            let is_focus = Some(i) == focus;
            let is_neighbor = neighbors.contains(&i);
            let is_current = current == Some(node.rel.as_str());
            // Color by top-level folder; root notes use the accent.
            let group = node.rel.split_once('/').map(|(f, _)| f).unwrap_or("");
            let base = *colors
                .entry(group)
                .or_insert_with(|| if group.is_empty() { mix(theme.accent, theme.muted, 0.35) } else { theme.hashed_color(group) });
            let mut color = if is_current { theme.accent } else { base };
            if dim && !is_focus && !is_neighbor {
                color = mix(theme.bg, color, 0.3);
            }
            if is_focus || is_current {
                // Soft glow halo
                for (k, a) in [(2.6, 0.06), (1.9, 0.12), (1.45, 0.2)] {
                    painter.circle_filled(p, r * k, with_alpha(theme.accent, a));
                }
                color = theme.accent;
                painter.add(std::mem::take(&mut discs));
                painter.circle_filled(p, r, color);
                painter.circle_stroke(p, r, Stroke::new(1.0_f32, with_alpha(theme.bg, 0.6)));
            } else {
                if is_neighbor {
                    color = mix(color, theme.accent, 0.5);
                }
                disc_into(&mut discs, p, r, color, mix(color, theme.bg, 0.6), feather);
            }
            // Labels fade in with zoom; dense graphs need more zoom before labels show.
            let alpha = if is_focus || is_neighbor || is_current {
                1.0
            } else if dim {
                fade * 0.3
            } else {
                fade
            };
            if alpha > 0.02 {
                let tc = with_alpha(if is_focus || is_current { theme.strong } else { theme.text }, alpha);
                let size = if is_focus || is_current { 13.0 } else { 12.0 };
                painter.text(pos2(p.x, p.y + r + 3.0), Align2::CENTER_TOP, &node.name, FontId::proportional(size), tc);
            }
        }
        painter.add(discs);

        // Overlay: stats.
        painter.text(
            rect.left_bottom() + vec2(10.0, -10.0),
            Align2::LEFT_BOTTOM,
            format!("{} notes · {} links · scroll to zoom, drag to pan", self.nodes.len(), self.edges.len()),
            FontId::proportional(11.0),
            theme.faint,
        );

        if hover.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked()
            && let Some(i) = hover
        {
            return Some(self.nodes[i].rel.clone());
        }
        None
    }

    fn hit(&self, p: Vec2, radius: f32) -> Option<usize> {
        let mut best = None;
        let mut best_d = radius * radius;
        for (i, n) in self.nodes.iter().enumerate() {
            if n.degree == 0 && !self.show_orphans {
                continue;
            }
            let d = (n.pos - p).length_sq();
            if d < best_d {
                best_d = d;
                best = Some(i);
            }
        }
        best
    }

    #[cfg(test)]
    pub fn edge_count(&self) -> usize {
        self.edges.len()
    }

    #[cfg(test)]
    pub fn step_for_bench(&mut self) {
        self.step();
    }

    pub fn reset_view(&mut self) {
        self.auto_fit = true;
        self.heat = self.heat.max(0.3);
    }
}

/// A line with soft edges: full color along the middle, fading out over `feather` on each side.
fn line_into(mesh: &mut Mesh, a: Pos2, b: Pos2, width: f32, color: Color32, feather: f32) {
    let d = b - a;
    let len = d.length();
    // Links shorter than a pixel only add overdraw.
    if len < 1.0 {
        return;
    }
    let n = vec2(-d.y, d.x) / len;
    let core = (width - feather).max(0.0) * 0.5;
    let base = mesh.vertices.len() as u32;
    let strips: &[(f32, Color32)] = if core > 0.0 {
        &[(-core - feather, Color32::TRANSPARENT), (-core, color), (core, color), (core + feather, Color32::TRANSPARENT)]
    } else {
        &[(-feather, Color32::TRANSPARENT), (0.0, color), (feather, Color32::TRANSPARENT)]
    };
    for &(off, c) in strips {
        mesh.colored_vertex(a + n * off, c);
        mesh.colored_vertex(b + n * off, c);
    }
    for i in 0..strips.len() as u32 - 1 {
        let k = base + 2 * i;
        mesh.add_triangle(k, k + 1, k + 2);
        mesh.add_triangle(k + 1, k + 3, k + 2);
    }
}

/// A filled circle with a one-point rim and a soft outer edge. Small ones skip the rim.
fn disc_into(mesh: &mut Mesh, c: Pos2, r: f32, fill: Color32, rim: Color32, feather: f32) {
    let segments = ((r * 1.6) as u32).clamp(6, 40);
    let with_rim = [(r - 0.5, fill), (r - 0.5, rim), (r + 0.5, rim), (r + 0.5 + feather, Color32::TRANSPARENT)];
    let plain = [(r, fill), (r + feather, Color32::TRANSPARENT)];
    let rings: &[(f32, Color32)] = if r >= 2.5 { &with_rim } else { &plain };
    let per = rings.len() as u32;
    let center = mesh.vertices.len() as u32;
    mesh.reserve_vertices(1 + (segments * per) as usize);
    mesh.reserve_triangles((segments * (1 + 2 * (per - 1))) as usize);
    mesh.colored_vertex(c, fill);
    let first = center + 1;
    // Walk round the circle by rotating, rather than a sin and cos per point.
    let step = std::f32::consts::TAU / segments as f32;
    let (sin, cos) = step.sin_cos();
    let mut dir = vec2(1.0, 0.0);
    for _ in 0..segments {
        for &(rad, col) in rings {
            mesh.colored_vertex(c + dir * rad.max(0.0), col);
        }
        dir = vec2(dir.x * cos - dir.y * sin, dir.x * sin + dir.y * cos);
    }
    let ring = |i: u32, k: u32| first + (i % segments) * per + k;
    for i in 0..segments {
        mesh.add_triangle(center, ring(i, 0), ring(i + 1, 0));
        for k in 0..per - 1 {
            if rings[k as usize].0 == rings[k as usize + 1].0 {
                continue;
            }
            mesh.add_triangle(ring(i, k), ring(i + 1, k), ring(i, k + 1));
            mesh.add_triangle(ring(i + 1, k), ring(i + 1, k + 1), ring(i, k + 1));
        }
    }
}
