use super::EguiWasos;

pub(super) struct Meter {
    last: Option<i64>,
    elapsed: u64,
    count: u64,
    peak: u64,
    pub(super) values: Option<[u64; 3]>,
}

impl Meter {
    pub(super) const fn new() -> Self {
        Self {
            last: None,
            elapsed: 0,
            count: 0,
            peak: 0,
            values: None,
        }
    }

    pub(super) fn toggle(&mut self, now: i64) {
        let enable = self.last.is_none();
        *self = Self::new();
        if enable {
            self.last = Some(now);
        }
    }

    pub(super) fn sample(&mut self, now: i64) {
        let Some(last) = self.last else { return };
        if now < last {
            *self = Self::new();
            self.toggle(now);
            return;
        }
        let dt = now.abs_diff(last);
        self.last = Some(now);
        self.elapsed += dt;
        self.count += 1;
        self.peak = self.peak.max(dt);
        if self.elapsed >= 500 {
            self.values = Some([
                (1000 * self.count + self.elapsed / 2) / self.elapsed,
                (self.elapsed + self.count / 2) / self.count,
                self.peak,
            ]);
            self.count = 0;
            self.elapsed = 0;
            self.peak = 0;
        }
    }

    pub(super) fn panel(&mut self, ui: &mut EguiWasos, now: i64) {
        self.sample(now);
        if ui.button(16, 166, 104, 24, self.last.is_some(), [0.08, 0.53, 0.43]) {
            self.toggle(now);
        }
        label(ui, 173, b"FPS");
        if self.last.is_none() {
            return;
        }
        label(ui, 196, b"MS");
        label(ui, 213, b"MAX");
        for (i, y) in [173, 196, 213].into_iter().enumerate() {
            let Some(values) = self.values else {
                glyph(ui, 108, y, b'-');
                continue;
            };
            let n = values[i];
            if n > 999 {
                glyph(ui, 78, y, b'>');
            }
            let n = n.min(999);
            for (x, place) in [(88, 100), (98, 10), (108, 1)] {
                if n >= place || place == 1 {
                    glyph(ui, x, y, b'0' + (n / place % 10) as u8);
                }
            }
        }
    }
}

fn label(ui: &mut EguiWasos, y: u32, text: &[u8]) {
    for (i, &ch) in text.iter().enumerate() {
        glyph(ui, 24 + 10 * i as u32, y, ch);
    }
}

// Fuente local de 3 × 5. Agrupar píxeles consecutivos en un rectángulo.
fn glyph(ui: &mut EguiWasos, x: u32, y: u32, ch: u8) {
    let rows: [u8; 5] = match ch {
        b'0' => [7, 5, 5, 5, 7],
        b'1' => [2, 6, 2, 2, 7],
        b'2' => [7, 1, 7, 4, 7],
        b'3' => [7, 1, 7, 1, 7],
        b'4' => [5, 5, 7, 1, 1],
        b'5' | b'S' => [7, 4, 7, 1, 7],
        b'6' => [7, 4, 7, 5, 7],
        b'7' => [7, 1, 1, 2, 2],
        b'8' => [7, 5, 7, 5, 7],
        b'9' => [7, 5, 7, 1, 7],
        b'F' => [7, 4, 6, 4, 4],
        b'P' => [7, 5, 7, 4, 4],
        b'M' => [5, 7, 7, 5, 5],
        b'A' => [2, 5, 7, 5, 5],
        b'X' => [5, 5, 2, 5, 5],
        b'>' => [4, 2, 1, 2, 4],
        _ => [0, 0, 7, 0, 0],
    };
    for (row, bits) in rows.into_iter().enumerate() {
        let mut col = 0;
        while col < 3 {
            let start = col;
            while col < 3 && bits & (4 >> col) != 0 {
                col += 1;
            }
            if col > start {
                ui.rect(
                    (x + 2 * start) as f32,
                    (y + 2 * row as u32) as f32,
                    (2 * (col - start)) as f32,
                    2.0,
                    [0.92, 1.0, 0.97],
                    1.0,
                );
            }
            col += 1;
        }
    }
}
