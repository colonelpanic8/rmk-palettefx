//! Color types and HSV → RGB conversion.
//!
//! The HSV convention uses `h` sweeping a full turn over 0..=255
//! (so each 60° sector is 43 wide), `s`/`v` are ordinary 0..=255 fractions.

/// 8-bit HSV triple.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Hsv {
    pub h: u8,
    pub s: u8,
    pub v: u8,
}

impl Hsv {
    pub const fn new(h: u8, s: u8, v: u8) -> Self {
        Self { h, s, v }
    }
}

/// 8-bit RGB triple.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }
}

/// Alpha-compose `overlay` over `base` with straight 0..=255 coverage.
///
/// The endpoints are exact: zero returns `base`, and 255 returns `overlay`.
pub const fn blend_rgb(base: Rgb, overlay: Rgb, alpha: u8) -> Rgb {
    const fn channel(base: u8, overlay: u8, alpha: u8) -> u8 {
        let alpha = alpha as u32;
        (((base as u32) * (255 - alpha) + (overlay as u32) * alpha + 127) / 255) as u8
    }

    Rgb::new(
        channel(base.r, overlay.r, alpha),
        channel(base.g, overlay.g, alpha),
        channel(base.b, overlay.b, alpha),
    )
}

/// Integer HSV → RGB using the six-sector spectrum (same shape as the
/// `smart-leds` implementation). `h` partitions into 43-wide sectors; inside
/// each sector one channel holds at `v`, one at `p`, and the third ramps.
pub fn hsv_to_rgb(hsv: Hsv) -> Rgb {
    let h = hsv.h as u32;
    let s = hsv.s as u32;
    let v = hsv.v as u32;

    let sector = h / 43;
    let remainder = (h - sector * 43) * 6; // 0..=240 inside each sector

    let p = (v * (255 - s)) >> 8;
    let q = (v * (255 - ((s * remainder) >> 8))) >> 8;
    let t = (v * (255 - ((s * (255 - remainder)) >> 8))) >> 8;

    match sector {
        0 => Rgb::new(v as u8, t as u8, p as u8),
        1 => Rgb::new(q as u8, v as u8, p as u8),
        2 => Rgb::new(p as u8, v as u8, t as u8),
        3 => Rgb::new(p as u8, q as u8, v as u8),
        4 => Rgb::new(t as u8, p as u8, v as u8),
        _ => Rgb::new(v as u8, p as u8, q as u8),
    }
}

/// The inverse of [`hsv_to_rgb`], as near as 8 bits allow: the hue sector
/// comes from which channel is highest and lowest, the place inside it from
/// the ramping channel.
pub fn rgb_to_hsv(rgb: Rgb) -> Hsv {
    let (r, g, b) = (rgb.r as u32, rgb.g as u32, rgb.b as u32);
    let v = r.max(g).max(b);
    let p = r.min(g).min(b);
    if v == 0 || v == p {
        return Hsv::new(0, 0, v as u8);
    }
    let s = (255 - (p * 256 / v).min(255)) as u8;
    let span = v - p;
    // Rising sectors ramp from p to v, falling ones from v to p.
    let (sector, rising, ramp) = if r == v && b == p {
        (0, true, g)
    } else if g == v && b == p {
        (1, false, r)
    } else if g == v && r == p {
        (2, true, b)
    } else if b == v && r == p {
        (3, false, g)
    } else if b == v && g == p {
        (4, true, r)
    } else {
        (5, false, b)
    };
    let remainder = if rising {
        (ramp - p) * 240 / span
    } else {
        (v - ramp) * 240 / span
    };
    Hsv::new((sector * 43 + remainder / 6).min(255) as u8, s, v as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_to_hsv_round_trips_closely() {
        let mut worst = 0i32;
        for r in (0..=255).step_by(15) {
            for g in (0..=255).step_by(15) {
                for b in (0..=255).step_by(15) {
                    let back = hsv_to_rgb(rgb_to_hsv(Rgb::new(r as u8, g as u8, b as u8)));
                    for (x, y) in [(back.r, r), (back.g, g), (back.b, b)] {
                        worst = worst.max((x as i32 - y as i32).abs());
                    }
                }
            }
        }
        // hsv_to_rgb itself shifts by 8 bits and steps hue in sixths of a sector.
        assert!(worst <= 20, "worst channel error {worst}");
    }

    #[test]
    fn rgb_blend_preserves_exact_endpoints() {
        let base = Rgb::new(10, 20, 30);
        let overlay = Rgb::new(200, 150, 100);
        assert_eq!(blend_rgb(base, overlay, 0), base);
        assert_eq!(blend_rgb(base, overlay, 255), overlay);
    }
}
