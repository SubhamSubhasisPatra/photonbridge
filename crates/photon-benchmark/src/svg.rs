//! Minimal SVG charts (line and grouped bar) with no dependencies.

pub struct Series {
    pub name: String,
    pub points: Vec<(f64, f64)>,
}

const COLORS: [&str; 8] = ["#2563eb", "#dc2626", "#059669", "#d97706", "#7c3aed", "#0891b2", "#be185d", "#4b5563"];
const W: f64 = 860.0;
const H: f64 = 480.0;
const L: f64 = 78.0;
const R: f64 = 190.0;
const T: f64 = 48.0;
const B: f64 = 60.0;

fn nice_ticks(lo: f64, hi: f64, n: usize) -> Vec<f64> {
    let span = (hi - lo).max(1e-12);
    let raw = span / n as f64;
    let mag = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0].iter().map(|m| m * mag).find(|s| *s >= raw).unwrap_or(mag * 10.0);
    let mut v = Vec::new();
    let mut t = (lo / step).ceil() * step;
    while t <= hi + step * 1e-6 {
        v.push(t);
        t += step;
    }
    v
}

fn fmt(v: f64) -> String {
    if v == 0.0 {
        "0".into()
    } else if v.abs() >= 100.0 {
        format!("{v:.0}")
    } else if v.abs() >= 1.0 {
        format!("{v:.1}").trim_end_matches('0').trim_end_matches('.').to_string()
    } else if v.abs() >= 0.01 {
        format!("{v:.2}")
    } else {
        format!("{v:.0e}")
    }
}

fn frame(title: &str, xlabel: &str, ylabel: &str) -> String {
    format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 {W} {H}' font-family='-apple-system,Segoe UI,Helvetica,Arial,sans-serif' font-size='12'>\n\
         <rect width='{W}' height='{H}' fill='white'/>\n\
         <text x='{L}' y='26' font-size='16' font-weight='600' fill='#111827'>{title}</text>\n\
         <text x='{}' y='{}' text-anchor='middle' fill='#374151'>{xlabel}</text>\n\
         <text transform='translate(18,{}) rotate(-90)' text-anchor='middle' fill='#374151'>{ylabel}</text>\n",
        L + (W - L - R) / 2.0,
        H - 14.0,
        T + (H - T - B) / 2.0
    )
}

fn legend(names: &[&str]) -> String {
    let mut s = String::new();
    for (i, n) in names.iter().enumerate() {
        let y = T + 8.0 + i as f64 * 20.0;
        s += &format!(
            "<rect x='{}' y='{}' width='12' height='12' rx='2' fill='{}'/><text x='{}' y='{}' fill='#111827'>{}</text>\n",
            W - R + 16.0,
            y,
            COLORS[i % COLORS.len()],
            W - R + 34.0,
            y + 10.5,
            n
        );
    }
    s
}

/// Line chart. `log_y` plots the vertical axis logarithmically (non-positive
/// values are clamped to `floor`).
pub fn line_chart(title: &str, xlabel: &str, ylabel: &str, series: &[Series], log_y: Option<f64>) -> String {
    let mut s = frame(title, xlabel, ylabel);
    let ty = |v: f64| match log_y {
        Some(floor) => v.max(floor).log10(),
        None => v,
    };
    let pts: Vec<(f64, f64)> = series.iter().flat_map(|s| s.points.iter().map(|p| (p.0, ty(p.1)))).filter(|p| p.1.is_finite()).collect();
    if pts.is_empty() {
        return s + "</svg>\n";
    }
    let (x0, x1) = pts.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.0), b.max(p.0)));
    let (mut y0, mut y1) = pts.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.1), b.max(p.1)));
    if log_y.is_none() {
        y0 = y0.min(0.0);
    }
    if y1 - y0 < 1e-9 {
        y1 = y0 + 1.0;
    }
    let (x0, x1) = if x1 - x0 < 1e-9 { (x0 - 0.5, x1 + 0.5) } else { (x0, x1) };
    let px = |x: f64| L + (x - x0) / (x1 - x0) * (W - L - R);
    let py = |y: f64| H - B - (y - y0) / (y1 - y0) * (H - T - B);
    for t in nice_ticks(y0, y1, 6) {
        let label = if log_y.is_some() { format!("1e{}", fmt(t)) } else { fmt(t) };
        s += &format!(
            "<line x1='{L}' y1='{0}' x2='{1}' y2='{0}' stroke='#e5e7eb'/><text x='{2}' y='{3}' text-anchor='end' fill='#6b7280'>{label}</text>\n",
            py(t),
            W - R,
            L - 8.0,
            py(t) + 4.0
        );
    }
    for t in nice_ticks(x0, x1, 8) {
        s += &format!(
            "<line x1='{0}' y1='{1}' x2='{0}' y2='{2}' stroke='#f3f4f6'/><text x='{0}' y='{3}' text-anchor='middle' fill='#6b7280'>{4}</text>\n",
            px(t),
            T,
            H - B,
            H - B + 18.0,
            fmt(t)
        );
    }
    s += &format!("<rect x='{L}' y='{T}' width='{}' height='{}' fill='none' stroke='#9ca3af'/>\n", W - L - R, H - T - B);
    for (i, ser) in series.iter().enumerate() {
        let c = COLORS[i % COLORS.len()];
        let path: Vec<String> = ser.points.iter().filter(|p| ty(p.1).is_finite()).map(|p| format!("{:.1},{:.1}", px(p.0), py(ty(p.1)))).collect();
        s += &format!("<polyline fill='none' stroke='{c}' stroke-width='2' points='{}'/>\n", path.join(" "));
        for p in &path {
            let (x, y) = p.split_once(',').unwrap();
            s += &format!("<circle cx='{x}' cy='{y}' r='3' fill='{c}'/>\n");
        }
    }
    let names: Vec<&str> = series.iter().map(|s| s.name.as_str()).collect();
    s + &legend(&names) + "</svg>\n"
}

/// Grouped bar chart: one group per category, one bar per series.
pub fn bar_chart(title: &str, xlabel: &str, ylabel: &str, categories: &[String], series: &[(String, Vec<f64>)]) -> String {
    let mut s = frame(title, xlabel, ylabel);
    let y1 = series.iter().flat_map(|(_, v)| v.iter().copied()).filter(|v| v.is_finite()).fold(0.0f64, f64::max).max(1e-9) * 1.08;
    let py = |y: f64| H - B - y / y1 * (H - T - B);
    for t in nice_ticks(0.0, y1, 6) {
        s += &format!(
            "<line x1='{L}' y1='{0}' x2='{1}' y2='{0}' stroke='#e5e7eb'/><text x='{2}' y='{3}' text-anchor='end' fill='#6b7280'>{4}</text>\n",
            py(t),
            W - R,
            L - 8.0,
            py(t) + 4.0,
            fmt(t)
        );
    }
    let group = (W - L - R) / categories.len().max(1) as f64;
    let bar = group * 0.8 / series.len().max(1) as f64;
    for (ci, cat) in categories.iter().enumerate() {
        let gx = L + ci as f64 * group;
        s += &format!("<text x='{}' y='{}' text-anchor='middle' fill='#6b7280'>{cat}</text>\n", gx + group / 2.0, H - B + 18.0);
        for (si, (_, vals)) in series.iter().enumerate() {
            let v = vals.get(ci).copied().unwrap_or(0.0);
            if !v.is_finite() || v <= 0.0 {
                continue;
            }
            let x = gx + group * 0.1 + si as f64 * bar;
            s += &format!(
                "<rect x='{x:.1}' y='{:.1}' width='{:.1}' height='{:.1}' fill='{}'/>\n",
                py(v),
                bar * 0.92,
                H - B - py(v),
                COLORS[si % COLORS.len()]
            );
        }
    }
    s += &format!("<rect x='{L}' y='{T}' width='{}' height='{}' fill='none' stroke='#9ca3af'/>\n", W - L - R, H - T - B);
    let names: Vec<&str> = series.iter().map(|(n, _)| n.as_str()).collect();
    s + &legend(&names) + "</svg>\n"
}
