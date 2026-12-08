//! Colour maths used to draw what a bulb is currently showing.

/// Approximate on-screen colour of white light at a given temperature in kelvin.
pub fn kelvin_to_rgb(kelvin: u16) -> (u8, u8, u8) {
    let t = f64::from(kelvin.clamp(1000, 40000)) / 100.0;

    let r = if t <= 66.0 {
        255.0
    } else {
        329.698727446 * (t - 60.0).powf(-0.1332047592)
    };
    let g = if t <= 66.0 {
        99.4708025861 * t.ln() - 161.1195681661
    } else {
        288.1221695283 * (t - 60.0).powf(-0.0755148492)
    };
    let b = if t >= 66.0 {
        255.0
    } else if t <= 19.0 {
        0.0
    } else {
        138.5177312231 * (t - 10.0).ln() - 305.0447927307
    };

    (to_u8(r / 255.0), to_u8(g / 255.0), to_u8(b / 255.0))
}

/// Colour for a hue (0 to 360) and saturation (0 to 100) at full brightness.
pub fn hsv_to_rgb(hue: u16, saturation: u8) -> (u8, u8, u8) {
    let h = f64::from(hue % 360) / 60.0;
    let c = f64::from(saturation.min(100)) / 100.0;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let m = 1.0 - c;

    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };

    (to_u8(r + m), to_u8(g + m), to_u8(b + m))
}

fn to_u8(unit: f64) -> u8 {
    (unit * 255.0).round().clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primary_hues() {
        assert_eq!(hsv_to_rgb(0, 100), (255, 0, 0));
        assert_eq!(hsv_to_rgb(120, 100), (0, 255, 0));
        assert_eq!(hsv_to_rgb(240, 100), (0, 0, 255));
        assert_eq!(hsv_to_rgb(60, 100), (255, 255, 0));
    }

    #[test]
    fn zero_saturation_is_white_and_360_wraps() {
        assert_eq!(hsv_to_rgb(200, 0), (255, 255, 255));
        assert_eq!(hsv_to_rgb(360, 100), hsv_to_rgb(0, 100));
    }

    #[test]
    fn warm_white_is_warmer_than_cool_white() {
        let warm = kelvin_to_rgb(2700);
        let cool = kelvin_to_rgb(6500);
        assert_eq!(warm.0, 255);
        assert!(warm.2 < cool.2, "warm light has less blue");
        assert!(cool.0 >= 250 && cool.1 >= 250 && cool.2 >= 245);
    }
}
