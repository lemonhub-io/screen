//! Screen-recording locator.
//!
//! A recording is either the whole frame with a stable top bar, or a stable
//! axis-aligned window (the recording sitting inside a larger frame). The top
//! bar is the uniform strip above the first strong full-width edge.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Analysis {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub bar_px: u32,
    pub suggested_bar_px: u32,
    pub confidence: u32,
    pub is_screen: bool,
    pub content_x: u32,
    pub content_y: u32,
    pub content_w: u32,
    pub content_h: u32,
}

impl Analysis {
    pub fn full(width: u32, height: u32) -> Self {
        Self {
            x: 0,
            y: 0,
            width,
            height,
            bar_px: 0,
            suggested_bar_px: 0,
            confidence: 0,
            is_screen: false,
            content_x: 0,
            content_y: 0,
            content_w: width,
            content_h: height,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Bounds {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
}

impl Bounds {
    fn area(self) -> usize {
        self.x1.saturating_sub(self.x0).saturating_mul(self.y1.saturating_sub(self.y0))
    }

    fn full(w: usize, h: usize) -> Self {
        Self { x0: 0, y0: 0, x1: w, y1: h }
    }
}

#[derive(Clone, Copy, Debug)]
struct Cut {
    /// First row to keep, in grid coordinates.
    y: usize,
    score: f32,
    edge: f32,
    coverage: f32,
    bar_std: f32,
}

struct Grid {
    luma: Vec<u8>,
    w: usize,
    h: usize,
    step: usize,
    orig_w: usize,
    orig_h: usize,
}

struct FrameFind {
    bounds: Bounds,
    cut: Option<Cut>,
    used_window: bool,
}

pub fn analyze_frames(frames: &[&[u8]], width: usize, height: usize) -> Analysis {
    if frames.is_empty() || width < 2 || height < 2 {
        return Analysis::full(width as u32, height as u32);
    }
    let step = step_for(width, height);
    let grids: Vec<Grid> = frames
        .iter()
        .filter(|f| f.len() >= width.saturating_mul(height).saturating_mul(4))
        .map(|f| Grid::from_rgba(f, width, height, step))
        .collect();
    if grids.is_empty() {
        return Analysis::full(width as u32, height as u32);
    }

    let found: Vec<FrameFind> = grids.iter().map(locate).collect();
    consensus(&grids, &found)
}

pub fn refine_edge(
    rgba: &[u8],
    width: usize,
    height: usize,
    x: usize,
    region_w: usize,
    guess_y: usize,
    radius: usize,
) -> usize {
    if width < 2 || height < 2 || region_w == 0 || guess_y >= height {
        return guess_y.min(height.saturating_sub(1));
    }
    let x1 = (x + region_w).min(width);
    let x0 = x.min(x1);
    if x1 <= x0 {
        return guess_y;
    }
    let y_start = guess_y.saturating_sub(radius).max(1);
    let y_end = (guess_y + radius).min(height - 1);
    let stride = ((x1 - x0) / 480).max(1);
    let mut best_y = guess_y;
    let mut best = -1.0f32;
    for y in y_start..=y_end {
        let mut sum = 0u64;
        let mut covered = 0u64;
        let mut n = 0u64;
        let mut cx = x0;
        while cx < x1 {
            let i1 = ((y - 1) * width + cx) * 4;
            let i2 = (y * width + cx) * 4;
            if i2 + 2 < rgba.len() {
                let d = luma_at(rgba, i1).abs_diff(luma_at(rgba, i2)) as u64;
                sum += d;
                if d >= 18 {
                    covered += 1;
                }
                n += 1;
            }
            cx += stride;
        }
        if n == 0 {
            continue;
        }
        let edge = sum as f32 / n as f32;
        let coverage = covered as f32 / n as f32;
        let score = edge * (0.55 + coverage);
        if score > best {
            best = score;
            best_y = y;
        }
    }
    best_y
}

fn step_for(w: usize, h: usize) -> usize {
    (w.max(h) / 240).max(1)
}

fn luma_at(rgba: &[u8], i: usize) -> u8 {
    luma(rgba[i], rgba[i + 1], rgba[i + 2])
}

fn luma(r: u8, g: u8, b: u8) -> u8 {
    ((r as u16 * 77 + g as u16 * 150 + b as u16 * 29) >> 8) as u8
}

impl Grid {
    fn from_rgba(rgba: &[u8], orig_w: usize, orig_h: usize, step: usize) -> Self {
        let w = orig_w.div_ceil(step).max(1);
        let h = orig_h.div_ceil(step).max(1);
        let mut luma_px = vec![0u8; w * h];
        for y in 0..h {
            let oy = (y * step).min(orig_h - 1);
            for x in 0..w {
                let ox = (x * step).min(orig_w - 1);
                let i = (oy * orig_w + ox) * 4;
                if i + 2 < rgba.len() {
                    luma_px[y * w + x] = luma_at(rgba, i);
                }
            }
        }
        Self {
            luma: luma_px,
            w,
            h,
            step,
            orig_w,
            orig_h,
        }
    }
}

fn locate(grid: &Grid) -> FrameFind {
    let margins = uniform_margins(grid);
    if let Some(window) = find_window(grid) {
        if window.area().saturating_mul(100) < margins.area().saturating_mul(92) {
            return FrameFind {
                cut: find_cut(grid, window),
                bounds: window,
                used_window: true,
            };
        }
    }
    FrameFind {
        cut: find_cut(grid, margins),
        bounds: margins,
        used_window: false,
    }
}

fn uniform_margins(grid: &Grid) -> Bounds {
    let w = grid.w;
    let h = grid.h;
    if w < 8 || h < 8 {
        return Bounds::full(w, h);
    }
    let (row_mean, row_std) = mean_std_rows(&grid.luma, w, h);
    let (col_mean, col_std) = mean_std_cols(&grid.luma, w, h);
    let top = edge_run(&row_std, &row_mean, true);
    let bot = edge_run(&row_std, &row_mean, false);
    let left = edge_run(&col_std, &col_mean, true);
    let right = edge_run(&col_std, &col_mean, false);

    let mut b = Bounds::full(w, h);
    // Only the symmetric band is a bezel or letterbox. Extra top is the bar.
    if top >= 2 && bot >= 2 {
        let letter = top.min(bot);
        b.y0 = letter;
        b.y1 = h - letter;
    }
    if left >= 2 && right >= 2 {
        let side = left.min(right);
        b.x0 = side;
        b.x1 = w - side;
    }
    if b.area().saturating_mul(2) < w * h || b.x1 <= b.x0 + 4 || b.y1 <= b.y0 + 4 {
        return Bounds::full(w, h);
    }
    b
}

fn edge_run(std: &[f32], mean: &[f32], from_start: bool) -> usize {
    let n = std.len();
    if n == 0 {
        return 0;
    }
    let limit = n / 3;
    let edge_mean = if from_start { mean[0] } else { mean[n - 1] };
    let mut run = 0;
    while run < limit {
        let i = if from_start { run } else { n - 1 - run };
        if std[i] < 10.0 && (mean[i] - edge_mean).abs() < 22.0 {
            run += 1;
        } else {
            break;
        }
    }
    run
}

fn find_window(grid: &Grid) -> Option<Bounds> {
    let w = grid.w;
    let h = grid.h;
    if w < 24 || h < 24 {
        return None;
    }
    let h_lines = axis_lines(&grid.luma, w, h, true);
    let v_lines = axis_lines(&grid.luma, w, h, false);
    if h_lines.len() < 2 || v_lines.len() < 2 {
        return None;
    }

    let min_w = (w as f32 * 0.35) as usize;
    let min_h = (h as f32 * 0.35) as usize;
    let mut best: Option<(f32, Bounds)> = None;
    for &(top, top_s) in &h_lines {
        for &(bot, bot_s) in &h_lines {
            if bot <= top + min_h {
                continue;
            }
            for &(left, left_s) in &v_lines {
                for &(right, right_s) in &v_lines {
                    if right <= left + min_w {
                        continue;
                    }
                    let bw = right - left;
                    let bh = bot - top;
                    let area_ratio = (bw * bh) as f32 / (w * h) as f32;
                    if !(0.22..=0.90).contains(&area_ratio) {
                        continue;
                    }
                    let border = top_s + bot_s + left_s + right_s;
                    let score = border * (0.45 + area_ratio);
                    if best.map(|(s, _)| score > s).unwrap_or(true) {
                        best = Some((
                            score,
                            Bounds {
                                x0: left,
                                y0: top,
                                x1: right,
                                y1: bot,
                            },
                        ));
                    }
                }
            }
        }
    }
    let (score, bounds) = best?;
    if score < 80.0 {
        return None;
    }
    Some(bounds)
}

/// Strong axis-aligned edges, as the first pixel on the inner side of the edge.
/// `horizontal` searches rows; otherwise columns.
fn axis_lines(luma: &[u8], w: usize, h: usize, horizontal: bool) -> Vec<(usize, f32)> {
    let len = if horizontal { h } else { w };
    let span = if horizontal { w } else { h };
    let mut score = vec![0f32; len];
    let mut raw = vec![0f32; len];
    for i in 1..len {
        let mut sum = 0u64;
        let mut covered = 0usize;
        for j in 0..span {
            let (a, b) = if horizontal {
                (luma[(i - 1) * w + j], luma[i * w + j])
            } else {
                (luma[j * w + (i - 1)], luma[j * w + i])
            };
            let d = a.abs_diff(b) as u64;
            sum += d;
            if d >= 18 {
                covered += 1;
            }
        }
        let mean = sum as f32 / span as f32;
        let coverage = covered as f32 / span as f32;
        raw[i] = mean;
        // The border only exists along the window, so it will not cover the whole frame.
        if coverage >= 0.30 && mean >= 12.0 {
            score[i] = mean * coverage;
        }
    }
    let inset = (len as f32 * 0.04).ceil() as usize;
    let mut peaks = Vec::new();
    for i in inset.max(1)..len.saturating_sub(inset) {
        if score[i] <= 0.0 || raw[i] < 14.0 {
            continue;
        }
        let left = raw[i - 1];
        let right = raw.get(i + 1).copied().unwrap_or(0.0);
        if raw[i] < left || raw[i] < right {
            continue;
        }
        // Real borders jump well above the rows or columns beside them.
        // High-frequency content is only a little rougher than its neighbors.
        let beside = (left + right) * 0.5;
        if raw[i] < beside + 10.0 && raw[i] < beside * 1.7 {
            continue;
        }
        peaks.push((i, score[i]));
    }
    peaks.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    peaks.truncate(6);
    peaks
}

fn find_cut(grid: &Grid, bounds: Bounds) -> Option<Cut> {
    let w = grid.w;
    let x0 = bounds.x0;
    let x1 = bounds.x1;
    let y0 = bounds.y0;
    let y1 = bounds.y1;
    let cw = x1.saturating_sub(x0);
    let ch = y1.saturating_sub(y0);
    if cw < 8 || ch < 20 {
        return None;
    }
    let min_k = ((ch as f32 * 0.015).round() as usize).clamp(2, 10);
    // Title bars on a small window can be about a quarter of that window.
    let max_k = ((ch as f32 * 0.26).round() as usize).clamp(min_k + 1, ch / 2);

    let mut best: Option<Cut> = None;
    for k in min_k..=max_k {
        let y = y0 + k;
        if y >= y1 {
            break;
        }
        let mut edge_sum = 0u64;
        let mut pos = 0usize;
        let mut neg = 0usize;
        for x in x0..x1 {
            let above = grid.luma[(y - 1) * w + x] as i16;
            let below = grid.luma[y * w + x] as i16;
            let d = below - above;
            edge_sum += d.unsigned_abs() as u64;
            if d >= 12 {
                pos += 1;
            } else if d <= -12 {
                neg += 1;
            }
        }
        let edge = edge_sum as f32 / cw as f32;
        // A top bar changes in the same direction across its whole width.
        // Noise and a corner patch do not.
        let coverage = pos.max(neg) as f32 / cw as f32;
        if coverage < 0.72 || edge < 11.0 {
            continue;
        }
        let (bar_mean, bar_std) = region_stats(&grid.luma, w, x0, x1, y0, y);
        let body_end = (y + k.max(6)).min(y1);
        if body_end <= y {
            continue;
        }
        let (body_mean, body_std) = region_stats(&grid.luma, w, x0, x1, y, body_end);
        let internal = if k >= 2 {
            mean_row_delta(&grid.luma, w, x0, x1, y0 + 1, y)
        } else {
            0.0
        };
        let contrast = (bar_mean - body_mean).abs();
        let flatter = body_std - bar_std;
        if contrast < 8.0 && flatter < 6.0 {
            continue;
        }
        if internal > edge * 0.85 && contrast < 18.0 {
            continue;
        }
        let score = edge * (0.55 + coverage) + contrast * 0.45 + flatter.max(0.0) * 0.35 - internal * 0.4;
        if best.as_ref().map(|b| score > b.score).unwrap_or(true) {
            best = Some(Cut {
                y,
                score,
                edge,
                coverage,
                bar_std,
            });
        }
    }
    best
}

fn consensus(grids: &[Grid], found: &[FrameFind]) -> Analysis {
    let grid0 = &grids[0];
    let n = found.len();
    let full = Analysis::full(grid0.orig_w as u32, grid0.orig_h as u32);

    let window_frames: Vec<&FrameFind> = found.iter().filter(|f| f.used_window).collect();
    let window_ok = stable_windows(grids, &window_frames);
    let bounds = if window_ok {
        median_bounds(grids, &window_frames)
    } else {
        median_bounds_all(grids, found)
    };

    let cuts: Vec<&Cut> = found.iter().filter_map(|f| f.cut.as_ref()).collect();
    let cut_y = median_usize(cuts.iter().map(|c| c.y));
    let tolerant = (grid0.h as f32 * 0.035).ceil().max(2.0) as usize;
    let agreeing: Vec<&Cut> = cuts
        .iter()
        .copied()
        .filter(|c| cut_y.is_some_and(|y| c.y.abs_diff(y) <= tolerant))
        .collect();

    let bar_mode = bar_is_stable(grids, bounds, cut_y, &agreeing, n);
    let is_screen = bar_mode || window_ok;
    if !is_screen && agreeing.is_empty() && !window_ok {
        // Still publish a weak suggestion when a single frame had a cut.
        if let Some(y) = cut_y {
            return suggestion_only(grid0, bounds, y, &agreeing, false);
        }
        return full;
    }

    let (content_x, content_y, content_w, content_h) = bounds_px(grid0, bounds);
    let suggested = cut_y
        .filter(|_| !agreeing.is_empty())
        .map(|y| row_px(y, grid0).saturating_sub(content_y))
        .unwrap_or(0)
        .min(content_h.saturating_sub(2));

    let apply_bar = if bar_mode { suggested } else { 0 };
    let crop_y = content_y + apply_bar;
    let crop_h = content_h.saturating_sub(apply_bar);
    if crop_h < 2 || content_w < 2 {
        return full;
    }

    let confidence = confidence_of(&agreeing, grids, bounds, cut_y, window_ok, bar_mode);
    let use_auto = is_screen && confidence >= 450;
    if use_auto {
        Analysis {
            x: content_x,
            y: crop_y,
            width: content_w,
            height: crop_h,
            bar_px: apply_bar,
            suggested_bar_px: suggested,
            confidence,
            is_screen: true,
            content_x,
            content_y,
            content_w,
            content_h,
        }
    } else {
        let mut weak = suggestion_only(grid0, bounds, cut_y.unwrap_or(bounds.y0), &agreeing, false);
        weak.confidence = confidence;
        weak
    }
}

fn suggestion_only(grid: &Grid, bounds: Bounds, cut_y: usize, agreeing: &[&Cut], is_screen: bool) -> Analysis {
    let (content_x, content_y, content_w, content_h) = bounds_px(grid, bounds);
    let suggested = if agreeing.is_empty() {
        0
    } else {
        row_px(cut_y, grid).saturating_sub(content_y).min(content_h.saturating_sub(2))
    };
    Analysis {
        x: 0,
        y: 0,
        width: grid.orig_w as u32,
        height: grid.orig_h as u32,
        bar_px: 0,
        suggested_bar_px: suggested,
        confidence: if suggested > 0 { 280 } else { 0 },
        is_screen,
        content_x,
        content_y,
        content_w,
        content_h,
    }
}

fn bar_is_stable(grids: &[Grid], bounds: Bounds, cut_y: Option<usize>, agreeing: &[&Cut], n: usize) -> bool {
    let Some(y) = cut_y else {
        return false;
    };
    if agreeing.len() * 2 < n {
        return false;
    }
    let score = median_f32(&agreeing.iter().map(|c| c.score).collect::<Vec<_>>());
    let edge = median_f32(&agreeing.iter().map(|c| c.edge).collect::<Vec<_>>());
    let coverage = median_f32(&agreeing.iter().map(|c| c.coverage).collect::<Vec<_>>());
    let bar_std = median_f32(&agreeing.iter().map(|c| c.bar_std).collect::<Vec<_>>());
    if n == 1 {
        return score >= 28.0 && edge >= 15.0 && coverage >= 0.6 && bar_std <= 24.0;
    }
    if score < 22.0 || coverage < 0.5 {
        return false;
    }
    let bar = Bounds {
        x0: bounds.x0,
        y0: bounds.y0,
        x1: bounds.x1,
        y1: y.max(bounds.y0 + 1).min(bounds.y1),
    };
    if bar.y1 <= bar.y0 {
        return false;
    }
    region_temporal_mad(grids, bar) <= 14.0
}

fn stable_windows(grids: &[Grid], windows: &[&FrameFind]) -> bool {
    let n = grids.len();
    if windows.len() * 2 < n || windows.len() < 1 {
        return false;
    }
    let ys: Vec<usize> = windows.iter().map(|f| f.bounds.y0).collect();
    let xs: Vec<usize> = windows.iter().map(|f| f.bounds.x0).collect();
    let ye: Vec<usize> = windows.iter().map(|f| f.bounds.y1).collect();
    let xe: Vec<usize> = windows.iter().map(|f| f.bounds.x1).collect();
    let tol_y = (grids[0].h as f32 * 0.03).ceil().max(2.0) as usize;
    let tol_x = (grids[0].w as f32 * 0.03).ceil().max(2.0) as usize;
    let my = median_usize(ys.iter().copied()).unwrap_or(0);
    let mx = median_usize(xs.iter().copied()).unwrap_or(0);
    let my1 = median_usize(ye.iter().copied()).unwrap_or(0);
    let mx1 = median_usize(xe.iter().copied()).unwrap_or(0);
    let close = |v: &[usize], m: usize, tol: usize| v.iter().filter(|p| p.abs_diff(m) <= tol).count() * 2 >= n;
    close(&ys, my, tol_y) && close(&xs, mx, tol_x) && close(&ye, my1, tol_y) && close(&xe, mx1, tol_x)
}

fn median_bounds(grids: &[Grid], frames: &[&FrameFind]) -> Bounds {
    let _ = grids;
    Bounds {
        x0: median_usize(frames.iter().map(|f| f.bounds.x0)).unwrap_or(0),
        y0: median_usize(frames.iter().map(|f| f.bounds.y0)).unwrap_or(0),
        x1: median_usize(frames.iter().map(|f| f.bounds.x1)).unwrap_or(0),
        y1: median_usize(frames.iter().map(|f| f.bounds.y1)).unwrap_or(0),
    }
}

fn median_bounds_all(grids: &[Grid], found: &[FrameFind]) -> Bounds {
    if found.is_empty() {
        return Bounds::full(grids[0].w, grids[0].h);
    }
    Bounds {
        x0: median_usize(found.iter().map(|f| f.bounds.x0)).unwrap_or(0),
        y0: median_usize(found.iter().map(|f| f.bounds.y0)).unwrap_or(0),
        x1: median_usize(found.iter().map(|f| f.bounds.x1)).unwrap_or(grids[0].w),
        y1: median_usize(found.iter().map(|f| f.bounds.y1)).unwrap_or(grids[0].h),
    }
}

fn confidence_of(
    agreeing: &[&Cut],
    grids: &[Grid],
    bounds: Bounds,
    cut_y: Option<usize>,
    window_ok: bool,
    bar_mode: bool,
) -> u32 {
    let n = grids.len() as f32;
    let agree = if n == 0.0 { 0.0 } else { agreeing.len() as f32 / n };
    let score = if agreeing.is_empty() {
        0.0
    } else {
        median_f32(&agreeing.iter().map(|c| c.score).collect::<Vec<_>>())
    };
    let mad = match cut_y {
        Some(y) if y > bounds.y0 => {
            let bar = Bounds {
                x0: bounds.x0,
                y0: bounds.y0,
                x1: bounds.x1,
                y1: y.min(bounds.y1),
            };
            if bar.y1 > bar.y0 && grids.len() > 1 {
                region_temporal_mad(grids, bar)
            } else {
                8.0
            }
        }
        _ => 18.0,
    };
    let mut c = agree * 380.0;
    c += ((18.0 - mad).max(0.0) / 18.0) * 320.0;
    c += (score / 70.0).min(1.0) * 220.0;
    if window_ok {
        c += 120.0;
    }
    if !bar_mode && !window_ok {
        c *= 0.45;
    }
    c.round().clamp(0.0, 1000.0) as u32
}

fn region_temporal_mad(grids: &[Grid], rect: Bounds) -> f32 {
    if grids.len() < 2 {
        return 0.0;
    }
    let mut acc = 0.0f32;
    for g in grids.iter().skip(1) {
        acc += region_mad(&grids[0], g, rect);
    }
    acc / (grids.len() - 1) as f32
}

fn region_mad(a: &Grid, b: &Grid, rect: Bounds) -> f32 {
    let w = a.w.min(b.w);
    let h = a.h.min(b.h);
    let x0 = rect.x0.min(w);
    let x1 = rect.x1.min(w);
    let y0 = rect.y0.min(h);
    let y1 = rect.y1.min(h);
    if x1 <= x0 || y1 <= y0 {
        return 99.0;
    }
    let mut s = 0u64;
    let mut n = 0u64;
    for y in y0..y1 {
        for x in x0..x1 {
            s += a.luma[y * a.w + x].abs_diff(b.luma[y * b.w + x]) as u64;
            n += 1;
        }
    }
    if n == 0 {
        99.0
    } else {
        s as f32 / n as f32
    }
}

fn bounds_px(grid: &Grid, b: Bounds) -> (u32, u32, u32, u32) {
    let x0 = axis_px(b.x0, grid.step, grid.orig_w, grid.w);
    let y0 = axis_px(b.y0, grid.step, grid.orig_h, grid.h);
    let x1 = axis_px(b.x1, grid.step, grid.orig_w, grid.w);
    let y1 = axis_px(b.y1, grid.step, grid.orig_h, grid.h);
    (x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0))
}

fn row_px(row: usize, grid: &Grid) -> u32 {
    axis_px(row, grid.step, grid.orig_h, grid.h)
}

fn axis_px(i: usize, step: usize, orig: usize, grid_len: usize) -> u32 {
    if i >= grid_len {
        orig as u32
    } else {
        (i.saturating_mul(step).min(orig)) as u32
    }
}

fn mean_std_rows(luma: &[u8], w: usize, h: usize) -> (Vec<f32>, Vec<f32>) {
    let mut mean = vec![0f32; h];
    let mut std = vec![0f32; h];
    for y in 0..h {
        let (m, s) = region_stats(luma, w, 0, w, y, y + 1);
        mean[y] = m;
        std[y] = s;
    }
    (mean, std)
}

fn mean_std_cols(luma: &[u8], w: usize, h: usize) -> (Vec<f32>, Vec<f32>) {
    let mut mean = vec![0f32; w];
    let mut std = vec![0f32; w];
    for x in 0..w {
        let mut sum = 0u64;
        for y in 0..h {
            sum += luma[y * w + x] as u64;
        }
        let m = sum as f32 / h as f32;
        let mut var = 0f32;
        for y in 0..h {
            let d = luma[y * w + x] as f32 - m;
            var += d * d;
        }
        mean[x] = m;
        std[x] = (var / h as f32).sqrt();
    }
    (mean, std)
}

fn region_stats(luma: &[u8], w: usize, x0: usize, x1: usize, y0: usize, y1: usize) -> (f32, f32) {
    let mut sum = 0u64;
    let mut n = 0u64;
    for y in y0..y1 {
        for x in x0..x1 {
            sum += luma[y * w + x] as u64;
            n += 1;
        }
    }
    if n == 0 {
        return (0.0, 0.0);
    }
    let mean = sum as f32 / n as f32;
    let mut var = 0f32;
    for y in y0..y1 {
        for x in x0..x1 {
            let d = luma[y * w + x] as f32 - mean;
            var += d * d;
        }
    }
    (mean, (var / n as f32).sqrt())
}

fn mean_row_delta(luma: &[u8], w: usize, x0: usize, x1: usize, y0: usize, y1: usize) -> f32 {
    if y1 <= y0 || x1 <= x0 {
        return 0.0;
    }
    let mut s = 0u64;
    let mut n = 0u64;
    for y in y0..y1 {
        for x in x0..x1 {
            s += luma[(y - 1) * w + x].abs_diff(luma[y * w + x]) as u64;
            n += 1;
        }
    }
    if n == 0 { 0.0 } else { s as f32 / n as f32 }
}

fn median_usize(mut vals: impl Iterator<Item = usize>) -> Option<usize> {
    let mut v: Vec<usize> = vals.by_ref().collect();
    if v.is_empty() {
        return None;
    }
    v.sort_unstable();
    Some(v[v.len() / 2])
}

fn median_f32(vals: &[f32]) -> f32 {
    if vals.is_empty() {
        return 0.0;
    }
    let mut v = vals.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    v[v.len() / 2]
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Img {
        w: usize,
        h: usize,
        rgba: Vec<u8>,
    }

    impl Img {
        fn fill(w: usize, h: usize, rgb: [u8; 3]) -> Self {
            let mut rgba = vec![255u8; w * h * 4];
            for px in rgba.chunks_exact_mut(4) {
                px[0] = rgb[0];
                px[1] = rgb[1];
                px[2] = rgb[2];
            }
            Self { w, h, rgba }
        }

        fn rect(&mut self, x: usize, y: usize, w: usize, h: usize, rgb: [u8; 3]) {
            for yy in y..(y + h).min(self.h) {
                for xx in x..(x + w).min(self.w) {
                    let i = (yy * self.w + xx) * 4;
                    self.rgba[i] = rgb[0];
                    self.rgba[i + 1] = rgb[1];
                    self.rgba[i + 2] = rgb[2];
                }
            }
        }

        fn noise(&mut self, x: usize, y: usize, w: usize, h: usize, seed: &mut u32) {
            for yy in y..(y + h).min(self.h) {
                for xx in x..(x + w).min(self.w) {
                    let i = (yy * self.w + xx) * 4;
                    let v = lcg(seed);
                    self.rgba[i] = v;
                    self.rgba[i + 1] = lcg(seed);
                    self.rgba[i + 2] = lcg(seed);
                }
            }
        }
    }

    fn lcg(seed: &mut u32) -> u8 {
        *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (*seed >> 16) as u8
    }

    fn screen_with_bar(bar: usize, seed: u32) -> Img {
        let mut img = Img::fill(180, 220, [12, 14, 18]);
        let mut s = seed;
        img.noise(0, bar, 180, 220 - bar, &mut s);
        // A few status icons so the bar is not a perfect flat field.
        img.rect(8, 6, 18, 8, [230, 230, 230]);
        img.rect(150, 6, 16, 8, [180, 220, 160]);
        img
    }

    #[test]
    fn stable_bar_is_a_screen_recording() {
        let img = screen_with_bar(28, 7);
        let frames = [img.rgba.as_slice(), img.rgba.as_slice(), img.rgba.as_slice()];
        let a = analyze_frames(&frames, img.w, img.h);
        assert!(a.is_screen, "{a:?}");
        assert!((a.bar_px as i32 - 28).abs() <= 1, "{a:?}");
        assert_eq!(a.y, a.bar_px);
        assert_eq!(a.width, 180);
        assert_eq!(a.height, 220 - a.bar_px);
    }

    #[test]
    fn changing_top_is_not_a_screen() {
        let mut body = Img::fill(160, 200, [30, 30, 30]);
        let mut s = 13;
        body.noise(0, 32, 160, 168, &mut s);
        let colors = [[220, 30, 30], [30, 180, 40], [30, 40, 210], [230, 200, 20]];
        let mut owned = Vec::new();
        for rgb in colors {
            let mut img = Img {
                w: body.w,
                h: body.h,
                rgba: body.rgba.clone(),
            };
            img.rect(0, 0, 160, 32, rgb);
            owned.push(img);
        }
        let frames: Vec<&[u8]> = owned.iter().map(|img| img.rgba.as_slice()).collect();
        let a = analyze_frames(&frames, 160, 200);
        assert!(!a.is_screen, "{a:?}");
        assert_eq!(a.bar_px, 0, "{a:?}");
    }

    #[test]
    fn noise_has_no_bar() {
        let mut img = Img::fill(120, 160, [0, 0, 0]);
        let mut s = 99;
        img.noise(0, 0, 120, 160, &mut s);
        let a = analyze_frames(&[img.rgba.as_slice(), img.rgba.as_slice()], img.w, img.h);
        assert!(!a.is_screen, "{a:?}");
        assert_eq!(a.suggested_bar_px, 0, "{a:?}");
        assert_eq!(a.width, 120);
        assert_eq!(a.height, 160);
    }

    #[test]
    fn letterbox_is_not_the_top_bar() {
        let mut img = Img::fill(160, 200, [0, 0, 0]);
        let mut s = 5;
        img.noise(0, 24, 160, 152, &mut s);
        let frames = [img.rgba.as_slice(), img.rgba.as_slice(), img.rgba.as_slice()];
        let a = analyze_frames(&frames, img.w, img.h);
        assert!(!a.is_screen, "{a:?}");
        assert_eq!(a.bar_px, 0, "{a:?}");
    }

    #[test]
    fn bezel_plus_status_bar() {
        let mut img = Img::fill(200, 240, [0, 0, 0]);
        img.rect(10, 10, 180, 220, [32, 36, 42]);
        let mut s = 11;
        img.noise(10, 34, 180, 196, &mut s);
        let frames = [img.rgba.as_slice(), img.rgba.as_slice(), img.rgba.as_slice()];
        let a = analyze_frames(&frames, img.w, img.h);
        assert!(a.is_screen, "{a:?}");
        assert!((a.content_x as i32 - 10).abs() <= 1, "{a:?}");
        assert!((a.bar_px as i32 - 24).abs() <= 2, "{a:?}");
        assert!((a.y as i32 - 34).abs() <= 2, "{a:?}");
    }

    #[test]
    fn window_on_a_desktop_loses_its_title_bar() {
        let mut img = Img::fill(220, 180, [170, 174, 176]);
        // Mild desktop texture that is not a flat letterbox.
        let mut s = 4;
        for y in 0..180 {
            for x in 0..220 {
                let i = (y * 220 + x) * 4;
                let n = lcg(&mut s) % 12;
                img.rgba[i] = 168 + n;
                img.rgba[i + 1] = 172 + n;
                img.rgba[i + 2] = 174;
            }
        }
        img.rect(36, 28, 150, 120, [24, 26, 30]);
        let mut s = 8;
        img.noise(36, 52, 150, 96, &mut s);
        let frames = [img.rgba.as_slice(), img.rgba.as_slice(), img.rgba.as_slice()];
        let a = analyze_frames(&frames, img.w, img.h);
        assert!(a.is_screen, "{a:?}");
        assert!((a.x as i32 - 36).abs() <= 2, "{a:?}");
        assert!((a.y as i32 - 52).abs() <= 3, "{a:?}");
        assert!((a.width as i32 - 150).abs() <= 3, "{a:?}");
    }

    #[test]
    fn half_width_edge_is_not_a_bar() {
        let mut img = Img::fill(180, 200, [0, 0, 0]);
        let mut s = 15;
        img.noise(0, 0, 180, 200, &mut s);
        img.rect(0, 0, 70, 30, [20, 20, 20]);
        let copy = Img {
            w: img.w,
            h: img.h,
            rgba: img.rgba.clone(),
        };
        let a = analyze_frames(&[img.rgba.as_slice(), copy.rgba.as_slice()], img.w, img.h);
        assert_eq!(a.bar_px, 0, "{a:?}");
        assert!(!a.is_screen, "{a:?}");
    }

    #[test]
    fn refine_locks_the_exact_row() {
        let mut img = Img::fill(100, 80, [250, 250, 250]);
        img.rect(0, 0, 100, 25, [10, 10, 12]);
        let y = refine_edge(&img.rgba, 100, 80, 0, 100, 22, 8);
        assert_eq!(y, 25, "refined {y}");
    }
}
