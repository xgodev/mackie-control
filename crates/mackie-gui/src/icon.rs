//! Responsibility: the menu bar icon, drawn in code -- three fader tracks with their caps at different heights.

/// Pixels per side: 22 points at 2x.
pub const SIZE: u32 = 44;

/// RGBA, black on transparent: macOS tints a template icon for the menu bar.
pub fn rgba() -> Vec<u8> {
    let mut px = vec![0u8; (SIZE * SIZE * 4) as usize];
    let mut fill = |x0: u32, y0: u32, w: u32, h: u32| {
        for y in y0..(y0 + h).min(SIZE) {
            for x in x0..(x0 + w).min(SIZE) {
                let i = ((y * SIZE + x) * 4) as usize;
                px[i + 3] = 255;
            }
        }
    };
    for (track, cap) in [(10, 24), (21, 10), (32, 18)] {
        fill(track, 6, 2, 32);
        fill(track - 4, cap, 10, 6);
    }
    px
}
