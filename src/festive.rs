//! Christmas decorations, 1 December to 6 January: snow, fairy lights, snow on the cards and a Santa
//! hat on the cog. Drawn shapes only; they never take clicks and never cover the open map.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use egui::{pos2, vec2, Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke};

const SNOW: Color32 = Color32::from_rgb(232, 240, 250);
const RED: Color32 = Color32::from_rgb(206, 46, 46);
const BULBS: [Color32; 4] = [Color32::from_rgb(235, 64, 52), Color32::from_rgb(255, 196, 64), Color32::from_rgb(64, 186, 104), Color32::from_rgb(74, 163, 255)];
/// Extra room the lights need above the bottom bar's buttons.
pub const LIGHTS_H: i8 = 10;

pub fn in_season() -> bool {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    matches!(month_day((secs / 86_400) as i64), (12, _) | (1, 1..=6))
}

/// Month and day (UTC) of a day counted from 1 January 1970.
fn month_day(days: i64) -> (i64, i64) {
    // Years counted from 1 March, so the leap day comes last.
    let day = (days + 719_468).rem_euclid(146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let of_year = day - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    (if month < 10 { month + 3 } else { month - 9 }, of_year - (153 * month + 2) / 5 + 1)
}

/// The same "random" 0..1 for the same number every frame.
fn noise(n: usize) -> f64 { ((n as f64 * 12.9898).sin() * 43_758.545_3).rem_euclid(1.0) }

/// Keeps the scene moving only while this window has focus, so it costs nothing during a game.
pub fn animate(ctx: &egui::Context) {
    if ctx.input(|i| i.focused) { ctx.request_repaint_after(Duration::from_millis(33)); }
}

pub fn snow(painter: &Painter, area: Rect, time: f64) {
    let count = ((area.width() * area.height()) / 14_000.0).clamp(20.0, 160.0) as usize;
    for i in 0..count {
        let size = noise(i * 3 + 1);
        let fall = (noise(i * 3 + 2) + time * (0.025 + 0.04 * size)).rem_euclid(1.0) as f32;
        let sway = (time * 0.6 + i as f64).sin() as f32 * 10.0;
        let at = pos2(area.left() + noise(i * 3) as f32 * area.width() + sway, area.top() - 4.0 + fall * (area.height() + 8.0));
        painter.circle_filled(at, 1.2 + 2.0 * size as f32, SNOW.gamma_multiply(0.35 + 0.4 * size as f32));
    }
}

/// A string of lights hanging from the top edge of `area`.
pub fn lights(painter: &Painter, area: Rect, time: f64) {
    let spans = (area.width() / 64.0).ceil().max(1.0) as usize;
    let step = area.width() / spans as f32;
    let wire = |x: f32| {
        let part = (x / step).fract();
        pos2(area.left() + x, area.top() + 1.0 + 16.0 * part * (1.0 - part))
    };
    let points: Vec<Pos2> = (0..=spans * 8).map(|i| wire(i as f32 * step / 8.0)).collect();
    painter.add(Shape::line(points, Stroke::new(1.0_f32, Color32::from_rgb(52, 84, 58))));
    for i in 0..spans * 2 {
        let bulb = wire((i as f32 + 0.5) * step / 2.0) + vec2(0.0, 4.0_f32);
        let color = BULBS[i % BULBS.len()];
        let glow = 0.65_f32 + 0.35 * (time * 1.6 + i as f64 * 1.9).sin() as f32;
        painter.circle_filled(bulb, 6.5, color.gamma_multiply(0.22 * glow));
        painter.circle_filled(bulb, 2.8, color.gamma_multiply(0.55 + 0.45 * glow));
    }
}

/// Snow draped over the top edge of a card, with a soft wavy lower edge.
pub fn snow_cap(painter: &Painter, card: Rect, seed: usize) {
    let (left, width) = (card.left() + 11.0, card.width() - 13.0);
    let steps = (width / 4.0).ceil().max(1.0) as usize;
    let mut mesh = egui::Mesh::default();
    let mut edge = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let part = i as f32 / steps as f32;
        let x = part * width;
        let wave = (x * 0.045 + seed as f32).sin() + 0.6 * (x * 0.11 + seed as f32 * 2.3).sin();
        // Thin at both ends, so it follows the card's round corners.
        let depth = (5.0 + 2.2 * wave) * (part.min(1.0 - part) * width / 14.0).min(1.0);
        let low = pos2(left + x, card.top() + depth);
        mesh.colored_vertex(pos2(left + x, card.top() - 1.0), SNOW);
        mesh.colored_vertex(low, SNOW);
        edge.push(low);
        if i > 0 {
            let n = i as u32 * 2;
            mesh.add_triangle(n - 2, n - 1, n);
            mesh.add_triangle(n - 1, n, n + 1);
        }
    }
    painter.add(Shape::mesh(mesh));
    painter.add(Shape::line(edge, Stroke::new(1.5_f32, Color32::from_rgb(176, 200, 226))));
}
/// A Santa hat whose brim is centred on `brim`.
pub fn santa_hat(painter: &Painter, brim: Pos2) {
    let tip = brim + vec2(9.0, -8.0);
    painter.add(Shape::convex_polygon(vec![brim + vec2(-7.0, 0.0), brim + vec2(-1.0, -11.0), brim + vec2(4.0, -11.5), brim + vec2(7.0, 0.0)], RED, Stroke::NONE));
    painter.add(Shape::convex_polygon(vec![brim + vec2(1.0, -11.5), brim + vec2(4.5, -11.5), tip, brim + vec2(4.5, -5.0)], RED, Stroke::NONE));
    painter.circle_filled(tip, 2.4, SNOW);
    painter.rect_filled(Rect::from_center_size(brim, vec2(18.0, 4.5)), CornerRadius::same(2), SNOW);
}

#[cfg(test)]
mod tests {
    use super::month_day;

    #[test]
    fn dates_come_out_right() {
        assert_eq!(month_day(0), (1, 1));
        assert_eq!(month_day(19_782), (2, 29)); // 2024
        assert_eq!(month_day(20_787), (11, 30)); // 2026
        assert_eq!(month_day(20_788), (12, 1));
        assert_eq!(month_day(20_824), (1, 6)); // 2027
        assert_eq!(month_day(20_825), (1, 7));
    }
}
