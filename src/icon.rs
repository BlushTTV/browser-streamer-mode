//! Zeichnet das Programmsymbol: ein Adressfeld, in dem statt der Adresse nur Punkte stehen.
//! Wird vom Programm (Symbol neben der Uhr) und von build.rs (Symbol der EXE) benutzt.

/// Abstand eines Punkts zum abgerundeten Rechteck (negativ = innen).
fn round_rect(x: f32, y: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let (dx, dy) = ((x - cx).abs() - hw + r, (y - cy).abs() - hh + r);
    dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r
}

/// Bild in Größe n×n, Farben 0xAARRGGBB (nicht vormultipliziert).
pub fn draw(n: usize, on: bool) -> Vec<u32> {
    let mut out = Vec::with_capacity(n * n);
    let px = 1.0 / n as f32;
    let small = n <= 24;
    for iy in 0..n {
        for ix in 0..n {
            let (x, y) = ((ix as f32 + 0.5) * px, (iy as f32 + 0.5) * px);
            let mut c = [0.0f32; 4];
            let mut put = |d: f32, col: [f32; 3], a: f32| {
                let k = (0.5 - d / px).clamp(0.0, 1.0) * a;
                let na = k + c[3] * (1.0 - k);
                if na > 0.0 {
                    for i in 0..3 {
                        c[i] = (col[i] * k + c[i] * c[3] * (1.0 - k)) / na;
                    }
                    c[3] = na;
                }
            };
            let t = (x + y) / 2.0;
            let mix = |a: [f32; 3], b: [f32; 3]| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t);
            let tile = if on { mix([139.0, 92.0, 246.0], [37.0, 99.0, 235.0]) } else { mix([120.0, 122.0, 134.0], [74.0, 76.0, 88.0]) };
            put(round_rect(x, y, 0.5, 0.5, 0.49, 0.49, 0.23), tile, 1.0);
            // Andeutung der Tabs über dem Adressfeld
            if !small {
                put(round_rect(x, y, 0.27, 0.235, 0.13, 0.045, 0.045), [255.0; 3], 0.55);
                put(round_rect(x, y, 0.58, 0.235, 0.13, 0.045, 0.045), [255.0; 3], 0.25);
            }
            let (cy, hh) = if small { (0.5, 0.21) } else { (0.53, 0.165) };
            put(round_rect(x, y, 0.5, cy, 0.41, hh, hh), [255.0; 3], 1.0);
            let dot = if small { 0.075 } else { 0.055 };
            for i in 0..3 {
                put((x - 0.27 - 0.23 * i as f32).hypot(y - cy) - dot, tile, 1.0);
            }
            // Aus: rotes Zeichen unten rechts
            if !on {
                put((x - 0.76).hypot(y - 0.76) - 0.24, [255.0; 3], 1.0);
                put((x - 0.76).hypot(y - 0.76) - 0.20, [220.0, 38.0, 38.0], 1.0);
                put(round_rect(x, y, 0.76, 0.76, 0.115, 0.035, 0.03), [255.0; 3], 1.0);
            }
            let b = |v: f32| v.round().clamp(0.0, 255.0) as u32;
            out.push(b(c[3] * 255.0) << 24 | b(c[0]) << 16 | b(c[1]) << 8 | b(c[2]));
        }
    }
    out
}