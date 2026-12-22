//! Shape of the Nyx "N" mark on a 32-unit grid.
//! Used by the window icon (main.rs) and the exe icon resource (build.rs).

/// Rounded square background.
pub fn inside_bg(fx: f32, fy: f32) -> bool {
    let cx = fx.clamp(7.5, 24.5);
    let cy = fy.clamp(7.5, 24.5);
    (fx - cx).powi(2) + (fy - cy).powi(2) <= 7.5 * 7.5
}

/// White "N" strokes: two side bars and a diagonal.
pub fn inside_glyph(fx: f32, fy: f32) -> bool {
    let left = (8.5..=11.5).contains(&fx) && (8.0..=24.0).contains(&fy);
    let right = (20.5..=23.5).contains(&fx) && (8.0..=24.0).contains(&fy);
    let vx = 11.0f32;
    let vy = 16.0f32;
    let t = (((fx - 10.0) * vx + (fy - 8.0) * vy) / (vx * vx + vy * vy)).clamp(0.0, 1.0);
    let px = 10.0 + vx * t;
    let py = 8.0 + vy * t;
    let diag = ((fx - px).powi(2) + (fy - py).powi(2)).sqrt() <= 1.9;
    left || right || diag
}
