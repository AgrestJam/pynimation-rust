// ANSI renderer.
//
// Two vertical pixels are packed into one terminal cell using the upper
// half-block character U+2580. The top pixel becomes the foreground colour and
// the bottom pixel the background colour, which doubles vertical resolution
// compared to one full-block per cell.
//
// We also skip re-emitting a colour when it has not changed since the previous
// cell, which shrinks the output noticeably on flat/gradient regions.

const BLOCK: [u8; 3] = [0xE2, 0x96, 0x80]; // UTF-8 for '▀'

#[inline]
fn push_u8(out: &mut Vec<u8>, v: u8) {
    if v >= 100 {
        out.push(b'0' + v / 100);
    }
    if v >= 10 {
        out.push(b'0' + (v / 10) % 10);
    }
    out.push(b'0' + v % 10);
}

/// Render one RGB frame (`width` x `2*height` pixels, rgb24) plus a status line.
pub fn render_frame(
    frame: &[u8],
    out: &mut Vec<u8>,
    width: usize,
    height: usize,
    status: &str,
) {
    out.clear();
    out.extend_from_slice(b"\x1b[H\x1b[0m");

    let w = width;
    let stride = w * 3;
    let mut cur_fg: i32 = -1;
    let mut cur_bg: i32 = -1;

    for row in 0..height {
        let top = 2 * row * stride;
        let bot = (2 * row + 1) * stride;
        for x in 0..w {
            let t = top + x * 3;
            let b = bot + x * 3;
            let (tr, tg, tb) = (frame[t], frame[t + 1], frame[t + 2]);
            let (br, bg, bb) = (frame[b], frame[b + 1], frame[b + 2]);

            let fg = ((tr as i32) << 16) | ((tg as i32) << 8) | tb as i32;
            let bgc = ((br as i32) << 16) | ((bg as i32) << 8) | bb as i32;

            if fg != cur_fg || bgc != cur_bg {
                out.extend_from_slice(b"\x1b[");
                let mut first = true;
                if fg != cur_fg {
                    out.extend_from_slice(b"38;2;");
                    push_u8(out, tr);
                    out.push(b';');
                    push_u8(out, tg);
                    out.push(b';');
                    push_u8(out, tb);
                    cur_fg = fg;
                    first = false;
                }
                if bgc != cur_bg {
                    if !first {
                        out.push(b';');
                    }
                    out.extend_from_slice(b"48;2;");
                    push_u8(out, br);
                    out.push(b';');
                    push_u8(out, bg);
                    out.push(b';');
                    push_u8(out, bb);
                    cur_bg = bgc;
                }
                out.push(b'm');
            }

            out.extend_from_slice(&BLOCK);
        }
        out.extend_from_slice(b"\r\n");
    }

    out.extend_from_slice(b"\x1b[0m");
    out.extend_from_slice(status.as_bytes());
    out.extend_from_slice(b"\x1b[K");
}

pub fn fmt_time(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    format!("{:02}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
}

pub fn make_status(
    title: &str,
    elapsed: f64,
    duration: Option<f64>,
    fps: f64,
    width: usize,
) -> String {
    let bar_w = ((width.saturating_sub(34)) / 2).clamp(8, 28);
    let ratio = match duration {
        Some(d) if d > 0.0 => (elapsed / d).clamp(0.0, 1.0),
        _ => 0.0,
    };
    let filled = (ratio * bar_w as f64).round() as usize;

    let mut bar = String::with_capacity(bar_w * 3);
    for i in 0..bar_w {
        bar.push(if i < filled { '█' } else { '░' });
    }

    let cur = fmt_time(elapsed);
    let tot = duration.map(fmt_time).unwrap_or_else(|| "--:--:--".to_string());

    // Reserve room for " [bar] cur/tot NNNfps".
    let reserve = bar_w + cur.len() + tot.len() + 14;
    let max_title = width.saturating_sub(reserve).max(1);
    let title_disp: String = title.chars().take(max_title).collect();

    format!(
        " {} [{}] {}/{} {:.0}fps ",
        title_disp, bar, cur, tot, fps
    )
}
