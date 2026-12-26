//! Icons, drawn as vectors so that they are sharp at every scale and need no files.

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, pos2};
use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Icon {
    Back,
    Forward,
    Reload,
    Close,
    Plus,
    Home,
    Star,
    StarFilled,
    Menu,
    Lock,
    Warning,
    Info,
    Document,
    Search,
    Globe,
    Clock,
    Download,
    Up,
    Down,
    Incognito,
    Settings,
    Trash,
    Edit,
    Logo,
}

/// Draw an icon that fills `rect`. Shapes are laid out on a grid of 24 by 24.
pub fn paint(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let scale = rect.width() / 24.0;
    let at = |x: f32, y: f32| pos2(rect.min.x + x * scale, rect.min.y + y * scale);
    let stroke = Stroke::new((1.8 * scale).max(1.2), color);
    let line = |points: &[(f32, f32)]| {
        painter.add(Shape::line(
            points.iter().map(|(x, y)| at(*x, *y)).collect(),
            stroke,
        ));
    };
    let outline = |points: &[(f32, f32)]| {
        painter.add(Shape::closed_line(
            points.iter().map(|(x, y)| at(*x, *y)).collect(),
            stroke,
        ));
    };
    let fill = |points: &[(f32, f32)]| {
        painter.add(Shape::convex_polygon(
            points.iter().map(|(x, y)| at(*x, *y)).collect(),
            color,
            Stroke::NONE,
        ));
    };
    let circle = |x: f32, y: f32, radius: f32| {
        painter.circle_stroke(at(x, y), radius * scale, stroke);
    };
    let dot = |x: f32, y: f32, radius: f32| {
        painter.circle_filled(at(x, y), radius * scale, color);
    };
    let arc = |x: f32, y: f32, radius: f32, from: f32, to: f32| {
        painter.add(Shape::line(
            arc_points(at(x, y), radius * scale, from, to),
            stroke,
        ));
    };

    match icon {
        Icon::Back => {
            line(&[(20.0, 12.0), (4.5, 12.0)]);
            line(&[(11.5, 5.0), (4.5, 12.0), (11.5, 19.0)]);
        }
        Icon::Forward => {
            line(&[(4.0, 12.0), (19.5, 12.0)]);
            line(&[(12.5, 5.0), (19.5, 12.0), (12.5, 19.0)]);
        }
        Icon::Reload => {
            arc(12.0, 12.0, 7.5, -0.25 * PI, 1.55 * PI);
            fill(&[(13.6, 10.4), (20.4, 10.4), (20.4, 3.6)]);
        }
        Icon::Close => {
            line(&[(6.0, 6.0), (18.0, 18.0)]);
            line(&[(18.0, 6.0), (6.0, 18.0)]);
        }
        Icon::Plus => {
            line(&[(12.0, 5.0), (12.0, 19.0)]);
            line(&[(5.0, 12.0), (19.0, 12.0)]);
        }
        Icon::Home => {
            line(&[(3.5, 12.0), (12.0, 4.0), (20.5, 12.0)]);
            line(&[(6.0, 10.5), (6.0, 20.0), (18.0, 20.0), (18.0, 10.5)]);
        }
        Icon::Star => {
            painter.add(Shape::closed_line(
                star(at(12.0, 12.6), 9.6 * scale),
                stroke,
            ));
        }
        Icon::StarFilled => {
            // A star is not convex, so it is filled with triangles around its centre. Those
            // have hard edges, which the outline smooths over.
            let points = star(at(12.0, 12.6), 9.4 * scale);
            let mut mesh = egui::Mesh::default();
            mesh.colored_vertex(at(12.0, 12.6), color);
            for (index, point) in points.iter().enumerate() {
                mesh.colored_vertex(*point, color);
                let next = (index + 1) % points.len();
                mesh.add_triangle(0, index as u32 + 1, next as u32 + 1);
            }
            painter.add(Shape::mesh(mesh));
            painter.add(Shape::closed_line(points, Stroke::new(1.0_f32, color)));
        }
        Icon::Menu => {
            for y in [5.5, 12.0, 18.5] {
                dot(12.0, y, 1.9);
            }
        }
        Icon::Lock => {
            painter.rect_filled(
                Rect::from_min_max(at(5.5, 10.5), at(18.5, 20.5)),
                2.0 * scale,
                color,
            );
            arc(12.0, 9.0, 4.0, PI, TAU);
            line(&[(8.0, 9.0), (8.0, 11.0)]);
            line(&[(16.0, 9.0), (16.0, 11.0)]);
        }
        Icon::Warning => {
            outline(&[(12.0, 4.0), (21.5, 20.0), (2.5, 20.0)]);
            line(&[(12.0, 9.5), (12.0, 14.5)]);
            dot(12.0, 17.2, 1.1);
        }
        Icon::Info => {
            circle(12.0, 12.0, 9.0);
            line(&[(12.0, 11.0), (12.0, 16.5)]);
            dot(12.0, 7.8, 1.2);
        }
        Icon::Document => {
            outline(&[
                (6.0, 3.5),
                (14.0, 3.5),
                (18.5, 8.0),
                (18.5, 20.5),
                (6.0, 20.5),
            ]);
            line(&[(13.5, 3.5), (13.5, 8.5), (18.5, 8.5)]);
        }
        Icon::Search => {
            circle(10.5, 10.5, 6.0);
            line(&[(15.0, 15.0), (20.5, 20.5)]);
        }
        Icon::Globe => {
            circle(12.0, 12.0, 9.0);
            line(&[(3.0, 12.0), (21.0, 12.0)]);
            let ellipse = (0..=32).map(|step| {
                let angle = step as f32 / 32.0 * TAU;
                at(12.0 + 4.0 * angle.cos(), 12.0 + 9.0 * angle.sin())
            });
            painter.add(Shape::line(ellipse.collect(), stroke));
        }
        Icon::Clock => {
            circle(12.0, 12.0, 9.0);
            line(&[(12.0, 6.5), (12.0, 12.0), (16.0, 14.5)]);
        }
        Icon::Download => {
            line(&[(12.0, 3.5), (12.0, 15.0)]);
            line(&[(6.5, 10.0), (12.0, 15.5), (17.5, 10.0)]);
            line(&[(4.5, 20.0), (19.5, 20.0)]);
        }
        Icon::Up => line(&[(6.0, 15.0), (12.0, 9.0), (18.0, 15.0)]),
        Icon::Down => line(&[(6.0, 9.0), (12.0, 15.0), (18.0, 9.0)]),
        Icon::Incognito => {
            line(&[(3.0, 11.0), (21.0, 11.0)]);
            fill(&[(8.0, 4.5), (16.0, 4.5), (17.5, 10.5), (6.5, 10.5)]);
            circle(7.8, 16.2, 3.0);
            circle(16.2, 16.2, 3.0);
            line(&[(10.8, 15.6), (13.2, 15.6)]);
        }
        Icon::Settings => {
            circle(12.0, 12.0, 6.2);
            circle(12.0, 12.0, 2.4);
            for tooth in 0..8 {
                let angle = tooth as f32 / 8.0 * TAU;
                let (sin, cos) = angle.sin_cos();
                line(&[
                    (12.0 + 6.4 * cos, 12.0 + 6.4 * sin),
                    (12.0 + 9.4 * cos, 12.0 + 9.4 * sin),
                ]);
            }
        }
        Icon::Trash => {
            line(&[(4.5, 6.5), (19.5, 6.5)]);
            line(&[(9.0, 6.0), (9.0, 3.8), (15.0, 3.8), (15.0, 6.0)]);
            line(&[(6.5, 7.0), (7.3, 20.2), (16.7, 20.2), (17.5, 7.0)]);
        }
        Icon::Edit => {
            outline(&[
                (5.0, 19.0),
                (5.8, 14.8),
                (15.8, 4.8),
                (19.2, 8.2),
                (9.2, 18.2),
            ]);
            line(&[(13.4, 7.2), (16.8, 10.6)]);
        }
        Icon::Logo => paint_logo(painter, rect),
    }
}

/// Rustrome's logo: a gear, for Rust, around a lens.
fn paint_logo(painter: &Painter, rect: Rect) {
    let center = rect.center();
    let radius = rect.width() / 2.0;
    let rust = Color32::from_rgb(0xce, 0x42, 0x2b);
    let deep = Color32::from_rgb(0x8f, 0x2a, 0x1a);
    for tooth in 0..12 {
        let angle = tooth as f32 / 12.0 * TAU;
        let around = |offset: f32, distance: f32| {
            let (sin, cos) = (angle + offset).sin_cos();
            center + egui::vec2(cos, sin) * radius * distance
        };
        painter.add(Shape::convex_polygon(
            vec![
                around(-0.15, 0.78),
                around(-0.09, 1.0),
                around(0.09, 1.0),
                around(0.15, 0.78),
            ],
            rust,
            Stroke::NONE,
        ));
    }
    painter.circle_filled(center, radius * 0.86, rust);
    painter.circle_filled(center, radius * 0.60, deep);
    painter.circle_filled(center, radius * 0.50, Color32::WHITE);
    painter.circle_filled(center, radius * 0.38, Color32::from_rgb(0x2f, 0x7d, 0xe1));
    painter.circle_filled(
        center + egui::vec2(-0.13, -0.13) * radius,
        radius * 0.10,
        Color32::from_white_alpha(200),
    );
}

/// The logo as pixels, for the window and task bar.
pub fn logo_pixels(size: u32) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    let half = size as f32 / 2.0;
    for y in 0..size {
        for x in 0..size {
            let dx = (x as f32 + 0.5 - half) / half;
            let dy = (y as f32 + 0.5 - half) / half;
            let distance = dx.hypot(dy);
            let tooth = (dy.atan2(dx) * 12.0).cos() > 0.0;
            let [r, g, b] = if distance < 0.38 {
                [0x2f, 0x7d, 0xe1]
            } else if distance < 0.50 {
                [0xff, 0xff, 0xff]
            } else if distance < 0.60 {
                [0x8f, 0x2a, 0x1a]
            } else {
                [0xce, 0x42, 0x2b]
            };
            let edge = if tooth { 1.0 } else { 0.86 };
            let alpha = ((edge - distance) * half + 0.5).clamp(0.0, 1.0);
            pixels.extend([r, g, b, (alpha * 255.0) as u8]);
        }
    }
    pixels
}

/// Part of a circle. Angles are clockwise from the right, because y points down.
pub fn arc_points(center: Pos2, radius: f32, from: f32, to: f32) -> Vec<Pos2> {
    const STEPS: usize = 28;
    (0..=STEPS)
        .map(|step| {
            let angle = from + (to - from) * step as f32 / STEPS as f32;
            center + egui::vec2(angle.cos(), angle.sin()) * radius
        })
        .collect()
}

fn star(center: Pos2, radius: f32) -> Vec<Pos2> {
    (0..10)
        .map(|point| {
            let angle = point as f32 / 10.0 * TAU - PI / 2.0;
            let distance = if point % 2 == 0 {
                radius
            } else {
                radius * 0.45
            };
            center + egui::vec2(angle.cos(), angle.sin()) * distance
        })
        .collect()
}
