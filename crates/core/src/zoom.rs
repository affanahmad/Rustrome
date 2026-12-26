//! Page zoom, using the same steps as Chrome.

pub const LEVELS: [f32; 16] = [
    0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 3.0, 4.0, 5.0,
];

const EPSILON: f32 = 0.001;

pub fn zoom_in(current: f32) -> f32 {
    LEVELS
        .into_iter()
        .find(|level| *level > current + EPSILON)
        .unwrap_or(LEVELS[LEVELS.len() - 1])
}

pub fn zoom_out(current: f32) -> f32 {
    LEVELS
        .into_iter()
        .rev()
        .find(|level| *level < current - EPSILON)
        .unwrap_or(LEVELS[0])
}

pub fn is_default(zoom: f32) -> bool {
    (zoom - 1.0).abs() < EPSILON
}

pub fn percent(zoom: f32) -> String {
    format!("{}%", (zoom * 100.0).round() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_through_levels_and_clamps() {
        assert_eq!(zoom_in(1.0), 1.1);
        assert_eq!(zoom_out(1.0), 0.9);
        assert_eq!(zoom_in(5.0), 5.0);
        assert_eq!(zoom_out(0.25), 0.25);
        // A value between two steps moves to the nearest step in that direction.
        assert_eq!(zoom_in(1.05), 1.1);
        assert_eq!(zoom_out(1.05), 1.0);
        assert_eq!(percent(0.33), "33%");
        assert!(is_default(zoom_out(zoom_in(1.0))));
    }
}
