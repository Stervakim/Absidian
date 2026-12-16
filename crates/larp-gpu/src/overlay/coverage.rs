//! Texture coverage is independent of performance statistics (F9).
//! Count a texture once as soon as one of its original levels is available.
use super::{Band, Panel, Place, Row, Span, Tone, accent_rgb, ok_rgb, put, take_away};
use std::sync::Mutex;

static LAST: Mutex<Option<(u32, u32)>> = Mutex::new(None);

/// Called by the coverage worker, never from a texture request.
pub fn show_ntc_coverage(covered: u32, total: u32) {
    if total == 0 || covered > total {
        hide_ntc_coverage();
        return;
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if *last != Some((covered, total)) {
        put(Place::Coverage, panel(covered, total));
        *last = Some((covered, total));
    }
}

/// Remove the coverage panel without touching the other overlays.
pub fn hide_ntc_coverage() {
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.take().is_some() {
        take_away(Place::Coverage);
    }
}

fn grouped(value: u32) -> String {
    let mut text = value.to_string();
    let mut at = text.len();
    while at > 3 {
        at -= 3;
        text.insert(at, ' ');
    }
    text
}

fn panel(covered: u32, total: u32) -> Panel {
    // Floor rather than round: even the very last texture must be counted
    // before showing 100%. The font contains printable ASCII only.
    let fraction = |scale: u64| u64::from(covered) * scale / u64::from(total);
    let bp = fraction(10_000);
    let percent = format!("{}.{:02}%", bp / 100, bp % 100);
    let maximum = grouped(total);
    let columns = (8 + 2 * maximum.len() as u16).max(22);
    let counts = format!("{} / {maximum}", grouped(covered));
    let left = format!("{} left", grouped(total - covered));
    let colour = if covered == total { ok_rgb() } else { accent_rgb() };
    let line = |label: String, data: String, tone| Row {
        band: Band::Plain,
        spans: vec![
            Span { column: 0, text: label, tone: Tone::Rgb(colour) },
            Span { column: columns - data.len() as u16, text: data, tone },
        ],
    };
    Panel {
        columns,
        rows: vec![
            line("NTC".into(), counts, Tone::Text),
            Row {
                band: Band::Meter {
                    parts: vec![(fraction(u64::from(u16::MAX)) as u16, colour)],
                    mark: None, thick: 5,
                },
                spans: vec![],
            },
            line(percent, left, Tone::Dim),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_shows_counts_remaining_and_fraction_without_false_completion() {
        let p = panel(38_716, 357_115);
        assert_eq!(p.rows[0].spans[1].text, "38 716 / 357 115");
        assert_eq!(p.rows[2].spans[0].text, "10.84%");
        assert_eq!(p.rows[2].spans[1].text, "318 399 left");
        assert_eq!(panel(0, 100).rows[2].spans[0].text, "0.00%");
        assert_eq!(panel(357_114, 357_115).rows[2].spans[0].text, "99.99%");
        let done = panel(u32::MAX, u32::MAX);
        assert_eq!(done.rows[2].spans[0].text, "100.00%");
        assert_eq!(done.rows[2].spans[1].text, "0 left");
        let Band::Meter { parts, .. } = &done.rows[1].band else { panic!("missing meter") };
        assert_eq!(parts[0].0, u16::MAX);
    }

    #[test]
    fn raster_fills_the_progress_track_at_different_scales() {
        use super::super::{Look, raster, row_height, top};
        for scale in [0.5, 1.0, 1.5, 2.0] {
            for n in [0, 25, 50, 100] {
                let p = panel(n, 100);
                let look = Look::corner(scale);
                let y = look.px(top(&p, &look) + row_height(&Band::Plain, &look) + 2);
                let margin = look.px(look.margin);
                let pic = raster(&p, look);
                let width = pic.width as usize;
                let start = y as usize * width + margin as usize;
                let track = &pic.pixels[start..start + width - 2 * margin as usize];
                let fill = if n == 100 { ok_rgb() } else { accent_rgb() };
                let expected = track.len() * n as usize / 100;
                let actual = track.iter().take_while(|&&rgb| rgb == fill).count();
                assert!(expected.abs_diff(actual) <= 1, "{scale}x {n}% {expected} vs {actual}");
            }
        }
    }

    #[test]
    fn coverage_preserves_width_and_fits_the_ascii_grid() {
        for n in [1, 100, 999, 1000, 357_115, 999_999, u32::MAX] {
            let empty = panel(0, n);
            assert_eq!(empty.columns, panel(n, n).columns);
            for p in [empty, panel(n / 2, n), panel(n, n)] {
                for row in &p.rows {
                    let mut end = 0;
                    for span in &row.spans {
                        assert!(span.text.is_ascii() && span.column >= end);
                        end = span.column + span.text.len() as u16 + 1;
                        assert!(end <= p.columns + 1);
                    }
                }
            }
        }
    }
}
