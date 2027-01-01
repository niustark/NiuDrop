// SPDX-License-Identifier: Apache-2.0
//! 传送门圆形悬浮窗：外圈进度光带、内圈六片光圈涡轮、外圈火焰火花粒子与流光。
//!
//! 只负责视觉模拟和 GPU 画布绘制；文字和图标由 `floatwin` 里的 GPUI 元素叠在上层。

use gpui::{point, px, Bounds, Hsla, PathBuilder, Pixels, Window};
use std::time::Instant;

const TAU: f32 = std::f32::consts::TAU;
const RING_R: f32 = 146.0;

/// 涡轮光圈几何参数（与界面演示稿保持一致）
const BLADE_COUNT: usize = 6;
const BLADE_OUTER_R: f32 = 139.5;
const BLADE_INNER_MAX: f32 = 112.0;
const BLADE_OUTER_SPAN: f32 = 64.0 * std::f32::consts::PI / 180.0;
const BLADE_INNER_SHIFT: f32 = 10.0 * std::f32::consts::PI / 180.0;
const BLADE_BOW: f32 = 0.20;

/// 发送过程中外圈（以及火花喷射起点）跟着涡轮外沿收拢的比例：
/// 随进度从 1 缩到 75% 进度时的 0.25，之后不再继续缩小。
fn outer_ring_scale(phase: PortalPhase, progress: f32) -> f32 {
    match phase {
        PortalPhase::Sending => (1.0 - progress.clamp(0.0, 1.0)).max(0.25),
        // 完成 100% 状态保持收拢后的小圈，不再弹回最大外框
        PortalPhase::Done => 0.25,
        _ => 1.0,
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum PortalPhase {
    Ready,
    Confirm,
    Sending,
    Receiving,
    Done,
}

#[derive(Clone)]
struct Spark {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    life: f32,
    max_life: f32,
    size: f32,
    /// 0..4 对应火焰调色板
    color: u8,
    streak: f32,
    curl: f32,
}

#[derive(Clone)]
pub(crate) struct PortalFrame {
    pub phase: PortalPhase,
    pub progress: f32,
    pub angle: f32,
    pub elapsed: f32,
    pub dark: bool,
    sparks: Vec<Spark>,
}

pub(crate) struct PortalFx {
    sparks: Vec<Spark>,
    last_tick: Option<Instant>,
    emit_acc: f32,
    burst_acc: f32,
    angle: f32,
    rng: u32,
}

impl Default for PortalFx {
    fn default() -> Self {
        Self {
            sparks: Vec::new(),
            last_tick: None,
            emit_acc: 0.0,
            burst_acc: 0.0,
            angle: 0.0,
            rng: 0x9e37_79b9,
        }
    }
}

impl PortalFx {
    /// 悬浮窗重新出现时清空上一轮的粒子和旋转角度
    pub(crate) fn reset(&mut self) {
        self.sparks.clear();
        self.last_tick = None;
        self.emit_acc = 0.0;
        self.burst_acc = 0.0;
        self.angle = 0.0;
    }

    fn rand(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        (x & 0x00ff_ffff) as f32 / 16_777_216.0
    }

    fn spawn_spark(&mut self, from_tip: bool, dir: f32, progress: f32, ring_scale: f32) {
        let tip_angle = -std::f32::consts::FRAC_PI_2 + TAU * progress;
        let is_tip = from_tip || self.rand() < 0.34;
        let angle = if is_tip {
            tip_angle + (self.rand() - 0.5) * 0.40
        } else {
            self.rand() * TAU
        };
        let radius = RING_R * ring_scale + self.rand() * 2.4;
        let cos = angle.cos();
        let sin = angle.sin();
        let x = cos * radius;
        let y = sin * radius;
        let radial = 38.0 + self.rand() * if is_tip { 130.0 } else { 96.0 };
        let tangential = (95.0 + self.rand() * if is_tip { 250.0 } else { 195.0 }) * dir;
        let vx = cos * radial - sin * tangential;
        let vy = sin * radial + cos * tangential;
        let spread = (self.rand() - 0.5) * 0.52;
        let cs = spread.cos();
        let sn = spread.sin();
        let rvx = vx * cs - vy * sn;
        let rvy = vx * sn + vy * cs;
        let hot = self.rand() < 0.22;
        let ember = !hot && self.rand() < 0.16;
        let life = if is_tip { 0.28 } else { 0.34 } + self.rand() * 0.36;
        let size = if hot {
            1.9 + self.rand() * 1.1
        } else if ember {
            1.3 + self.rand() * 0.8
        } else {
            0.9 + self.rand() * 0.9
        };
        let color = if hot {
            0
        } else {
            1 + (self.rand() * 3.999) as u8
        };
        let streak = if ember {
            0.012 + self.rand() * 0.012
        } else {
            0.05 + self.rand() * 0.045
        };
        let curl = (self.rand() - 0.5) * 210.0;
        self.sparks.push(Spark {
            x,
            y,
            vx: rvx,
            vy: rvy,
            life,
            max_life: life,
            size,
            color,
            streak,
            curl,
        });
    }

    /// 每帧推进：更新涡轮角度和火花物理，返回绘制快照
    pub(crate) fn step(
        &mut self,
        now: Instant,
        phase: PortalPhase,
        progress: f32,
        speed_mbps: f32,
        elapsed: f32,
        dark: bool,
    ) -> PortalFrame {
        let dt = match self.last_tick.replace(now) {
            Some(prev) => now.saturating_duration_since(prev).as_secs_f32().clamp(0.0, 0.04),
            None => 0.0,
        };
        let transferring = matches!(phase, PortalPhase::Sending | PortalPhase::Receiving);
        let sparking = transferring && progress < 0.995;
        let dir = if phase == PortalPhase::Receiving { -1.0 } else { 1.0 };
        if transferring {
            let spin_dur = (4.6 - speed_mbps * 0.11).clamp(1.6, 4.2);
            self.angle = (self.angle + dir * dt * TAU / spin_dur).rem_euclid(TAU);
        }
        if sparking {
            let speed_norm = (speed_mbps / 40.0).clamp(0.0, 1.0);
            let ring_scale = outer_ring_scale(phase, progress);
            let rate = 82.0 + speed_norm * 58.0;
            self.emit_acc += dt * rate;
            let mut guard = 0;
            while self.emit_acc >= 1.0 && guard < 10 {
                self.emit_acc -= 1.0;
                self.spawn_spark(false, dir, progress, ring_scale);
                guard += 1;
            }
            self.burst_acc += dt;
            if self.burst_acc >= 0.21 {
                self.burst_acc = 0.0;
                let count = 3 + (self.rand() * 2.999) as usize;
                for _ in 0..count {
                    let from_tip = self.rand() < 0.72;
                    self.spawn_spark(from_tip, dir, progress, ring_scale);
                }
            }
        } else {
            self.burst_acc = 0.0;
        }

        let drag = 0.955_f32.powf(dt * 60.0);
        let mut i = 0;
        while i < self.sparks.len() {
            let expired = {
                let p = &mut self.sparks[i];
                p.life -= dt;
                p.life <= 0.0
            };
            if expired {
                self.sparks.swap_remove(i);
                continue;
            }
            let p = &mut self.sparks[i];
            p.x += p.vx * dt;
            p.y += p.vy * dt;
            p.vx *= drag;
            p.vy *= drag;
            if p.curl != 0.0 {
                let dist = (p.x * p.x + p.y * p.y).sqrt().max(1.0);
                let tx = dir * (-p.y / dist);
                let ty = dir * (p.x / dist);
                p.vx += tx * p.curl * dt;
                p.vy += ty * p.curl * dt;
            }
            i += 1;
        }

        PortalFrame {
            phase,
            progress,
            angle: self.angle,
            elapsed,
            dark,
            sparks: self.sparks.clone(),
        }
    }
}

#[inline]
fn hsla_rgba(r: f32, g: f32, b: f32, a: f32) -> Hsla {
    let ri = r.clamp(0.0, 255.0).round() as u32;
    let gi = g.clamp(0.0, 255.0).round() as u32;
    let bi = b.clamp(0.0, 255.0).round() as u32;
    let mut c: Hsla = gpui::rgb((ri << 16) | (gi << 8) | bi).into();
    c.a = a.clamp(0.0, 1.0);
    c
}

fn mix_rgb(a: (f32, f32, f32), b: (f32, f32, f32), t: f32) -> (f32, f32, f32) {
    (
        a.0 + (b.0 - a.0) * t,
        a.1 + (b.1 - a.1) * t,
        a.2 + (b.2 - a.2) * t,
    )
}

fn set_butt_caps(pb: &mut PathBuilder) {
    if let gpui::PathStyle::Stroke(opts) = &mut pb.style {
        opts.line_cap = gpui::LineCap::Butt;
        opts.line_join = gpui::LineJoin::Round;
    }
}

fn stroke_arc(
    window: &mut Window,
    center: gpui::Point<Pixels>,
    radius: f32,
    a0: f32,
    a1: f32,
    width: f32,
    color: Hsla,
) {
    if color.a <= 0.002 || radius <= 0.0 || width <= 0.0 {
        return;
    }
    let arc_len = (a1 - a0).abs() * radius;
    let steps = ((arc_len / 9.0).ceil() as usize).clamp(2, 72);
    let mut pb = PathBuilder::stroke(px(width.max(0.35)));
    // 用平头端点减少 GPU 曲线细分开销；圆弧分段本身已有重叠，不会露出缺口
    set_butt_caps(&mut pb);
    for s in 0..=steps {
        let t = s as f32 / steps as f32;
        let ang = a0 + (a1 - a0) * t;
        let p = point(
            center.x + px(ang.cos() * radius),
            center.y + px(ang.sin() * radius),
        );
        if s == 0 {
            pb.move_to(p);
        } else {
            pb.line_to(p);
        }
    }
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

fn stroke_dot(window: &mut Window, cx: Pixels, cy: Pixels, x: f32, y: f32, radius: f32, color: Hsla) {
    if radius <= 0.05 || color.a <= 0.002 {
        return;
    }
    let bounds = Bounds::new(
        point(cx + px(x - radius), cy + px(y - radius)),
        gpui::size(px(radius * 2.0), px(radius * 2.0)),
    );
    window.paint_quad(gpui::fill(bounds, color).corner_radii(px(radius)));
}

/// 进度光带在舞台坐标上的火焰渐变取色（左上浅黄 → 右下橙红）
fn flame_gradient(x: f32, y: f32) -> (f32, f32, f32) {
    let t = ((x + 116.0) * 232.0 + (y + 150.0) * 300.0) / 143_824.0;
    let t = t.clamp(0.0, 1.0);
    let stops: [(f32, (f32, f32, f32)); 4] = [
        (0.0, (255.0, 227.0, 154.0)),
        (0.36, (255.0, 178.0, 77.0)),
        (0.72, (255.0, 138.0, 45.0)),
        (1.0, (255.0, 90.0, 38.0)),
    ];
    for pair in stops.windows(2) {
        let (t0, c0) = pair[0];
        let (t1, c1) = pair[1];
        if t >= t0 && t <= t1 {
            let f = if t1 > t0 { (t - t0) / (t1 - t0) } else { 0.0 };
            return mix_rgb(c0, c1, f);
        }
    }
    stops[3].1
}

/// 沿圆弧分段上色的渐变光带；相邻小段略微重叠并带圆头，拼成连续的火焰光带
fn stroke_gradient_arc(
    window: &mut Window,
    center: gpui::Point<Pixels>,
    radius: f32,
    a0: f32,
    a1: f32,
    width: f32,
    alpha: f32,
) {
    let sweep = a1 - a0;
    if sweep <= 0.0005 || alpha <= 0.002 {
        return;
    }
    let chunk = 12.0 * std::f32::consts::PI / 180.0;
    let count = ((sweep / chunk).ceil() as usize).max(1);
    let overlap = 0.012;
    for i in 0..count {
        let s0 = a0 + sweep * i as f32 / count as f32;
        let s1 = a0 + sweep * (i + 1) as f32 / count as f32;
        let mid = (s0 + s1) * 0.5;
        let (r, g, b) = flame_gradient(mid.cos() * radius, mid.sin() * radius);
        let seg_a0 = if i == 0 { s0 } else { s0 - overlap };
        let seg_a1 = if i + 1 == count { s1 } else { s1 + overlap };
        stroke_arc(window, center, radius, seg_a0, seg_a1, width, hsla_rgba(r, g, b, alpha));
    }
}

fn paint_pulse_rings(window: &mut Window, cx: Pixels, cy: Pixels, frame: &PortalFrame) {
    if frame.phase != PortalPhase::Ready && frame.phase != PortalPhase::Confirm {
        return;
    }
    let ready = frame.phase == PortalPhase::Ready;
    let period = if ready { 2.8 } else { 3.2 };
    let max_alpha = if ready { 0.55 } else { 0.35 };
    let count = if ready { 2 } else { 1 };
    for i in 0..count {
        let phase = ((frame.elapsed / period) + i as f32 * 0.5).rem_euclid(1.0);
        let scale = 0.90 + 0.26 * phase;
        let alpha = if phase < 0.18 {
            max_alpha * phase / 0.18
        } else {
            max_alpha * (1.0 - (phase - 0.18) / 0.82).max(0.0)
        };
        stroke_arc(
            window,
            point(cx, cy),
            140.0 * scale,
            0.0,
            TAU,
            1.4,
            hsla_rgba(255.0, 146.0, 48.0, alpha),
        );
    }
}

fn paint_orbit(window: &mut Window, cx: Pixels, cy: Pixels, frame: &PortalFrame) {
    if frame.phase != PortalPhase::Ready && frame.phase != PortalPhase::Confirm {
        return;
    }
    let dur = if frame.phase == PortalPhase::Ready { 2.3 } else { 3.4 };
    let rot = (frame.elapsed / dur).rem_euclid(1.0) * TAU;
    let start = rot + 218.0_f32.to_radians();
    let sweep = 142.0_f32.to_radians();
    let segments = 9usize;
    let overlap = 0.03;
    let center = point(cx, cy);
    for i in 0..segments {
        let t = (i as f32 + 0.5) / segments as f32;
        let a = start + sweep * i as f32 / segments as f32;
        let b = start + sweep * (i + 1) as f32 / segments as f32;
        let alpha = if t < 0.88 {
            (t / 0.88).powf(1.7) * 0.88
        } else {
            (1.0 - (t - 0.88) / 0.12).max(0.0) * 0.88
        };
        let (r, g, b_col) = if t < 0.80 {
            mix_rgb((255.0, 156.0, 56.0), (255.0, 229.0, 168.0), t / 0.80)
        } else if t < 0.94 {
            (255.0, 229.0, 168.0)
        } else {
            mix_rgb((255.0, 229.0, 168.0), (255.0, 139.0, 45.0), (t - 0.94) / 0.06)
        };
        let a0 = if i == 0 { a } else { a - overlap };
        let a1 = if i + 1 == segments { b } else { b + overlap };
        // 宽柔光用单条圆弧近似，亮芯再分段上色，弧段数量减半
        stroke_arc(
            window,
            center,
            143.0,
            a0,
            a1,
            7.5,
            hsla_rgba(r, g, b_col, alpha * 0.96),
        );
    }
    stroke_arc(
        window,
        center,
        143.0,
        start + sweep * 0.15,
        start + sweep * 0.95,
        12.0,
        hsla_rgba(255.0, 160.0, 70.0, 0.12),
    );
}

/// 光圈扇叶顶点（相对圆心坐标）
fn aperture_point(radius: f32, angle: f32) -> (f32, f32) {
    (radius * angle.cos(), radius * angle.sin())
}

fn quad_sample(p0: (f32, f32), c: (f32, f32), p1: (f32, f32), t: f32) -> (f32, f32) {
    let u = 1.0 - t;
    (
        u * u * p0.0 + 2.0 * u * t * c.0 + t * t * p1.0,
        u * u * p0.1 + 2.0 * u * t * c.1 + t * t * p1.1,
    )
}

fn trace_closed_polygon(pb: &mut PathBuilder, cx: Pixels, cy: Pixels, pts: &[(f32, f32)]) {
    let Some(&(x0, y0)) = pts.first() else {
        return;
    };
    pb.move_to(point(cx + px(x0), cy + px(y0)));
    for &(x, y) in &pts[1..] {
        pb.line_to(point(cx + px(x), cy + px(y)));
    }
    pb.line_to(point(cx + px(x0), cy + px(y0)));
}

fn paint_blades(window: &mut Window, cx: Pixels, cy: Pixels, frame: &PortalFrame) {
    if !matches!(frame.phase, PortalPhase::Sending | PortalPhase::Receiving) {
        return;
    }
    let p = frame.progress.clamp(0.0, 1.0);
    if p >= 0.995 {
        return;
    }
    let open_t = if frame.phase == PortalPhase::Sending { p } else { 1.0 - p };
    let scale = 1.0 - open_t;
    if scale <= 0.015 {
        return;
    }
    let inner_r = BLADE_INNER_MAX * open_t * scale;
    let outer_r = BLADE_OUTER_R * scale;
    if outer_r <= 0.4 {
        return;
    }
    let angle = frame.angle;
    let mut pts: Vec<(f32, f32)> = Vec::with_capacity(64);
    for i in 0..BLADE_COUNT {
        let a0 = (i as f32 / BLADE_COUNT as f32) * TAU - std::f32::consts::FRAC_PI_2 + angle;
        let a1 = a0 + BLADE_OUTER_SPAN;
        let a2 = a1 + BLADE_INNER_SHIFT;
        let a3 = a0 + BLADE_INNER_SHIFT;
        let o0 = aperture_point(outer_r, a0);
        let o1 = aperture_point(outer_r, a1);
        let i2 = aperture_point(inner_r, a2);
        let i3 = aperture_point(inner_r, a3);
        let mid_r = (outer_r + inner_r) * 0.5;
        let c1 = aperture_point(mid_r, (a1 + a2) * 0.5 + BLADE_BOW);
        let c2 = aperture_point(mid_r, (a3 + a0) * 0.5 + BLADE_BOW);

        pts.clear();
        let outer_steps = 10;
        let inner_steps = 10;
        let curve_steps = 6;
        for s in 0..=outer_steps {
            let t = s as f32 / outer_steps as f32;
            pts.push(aperture_point(outer_r, a0 + (a1 - a0) * t));
        }
        for s in 1..=curve_steps {
            let t = s as f32 / curve_steps as f32;
            pts.push(quad_sample(o1, c1, i2, t));
        }
        if inner_r > 0.01 {
            for s in 1..=inner_steps {
                let t = s as f32 / inner_steps as f32;
                pts.push(aperture_point(inner_r, a2 + (a3 - a2) * t));
            }
        } else {
            pts.push((0.0, 0.0));
        }
        for s in 1..=curve_steps {
            let t = s as f32 / curve_steps as f32;
            pts.push(quad_sample(i3, c2, o0, t));
        }

        let alpha = if i % 2 == 0 { 0.165 } else { 0.185 };
        let mut pb = PathBuilder::fill();
        trace_closed_polygon(&mut pb, cx, cy, &pts);
        if let Ok(path) = pb.build() {
            window.paint_path(path, hsla_rgba(255.0, 156.0, 58.0, alpha));
        }

        let (sr, sg, sb, sa) = if i % 2 == 0 {
            (255.0, 178.0, 86.0, 0.58)
        } else {
            (255.0, 220.0, 150.0, 0.72)
        };
        let mut spb = PathBuilder::stroke(px(1.4));
        set_butt_caps(&mut spb);
        trace_closed_polygon(&mut spb, cx, cy, &pts);
        if let Ok(path) = spb.build() {
            window.paint_path(path, hsla_rgba(sr, sg, sb, sa));
        }
    }
}

fn spark_rgb(color: u8) -> (f32, f32, f32) {
    match color {
        0 => (255.0, 247.0, 220.0),
        1 => (255.0, 226.0, 160.0),
        2 => (255.0, 194.0, 102.0),
        3 => (255.0, 157.0, 61.0),
        _ => (255.0, 122.0, 36.0),
    }
}

fn paint_sparks(window: &mut Window, cx: Pixels, cy: Pixels, frame: &PortalFrame) {
    // 火花全部用圆点/短尾圆点绘制（Quad 批处理），不再为每颗粒子或拖尾构建 GPU 路径，
    // 这是传送门拖拽和传输动画稳定保持高帧率的关键。
    for s in &frame.sparks {
        let t = (s.life / s.max_life).clamp(0.0, 1.0);
        let alpha = (t * 1.9).min(1.0) * (0.70 + 0.30 * t);
        if alpha <= 0.003 {
            continue;
        }
        let (r, g, b) = spark_rgb(s.color);
        let core_r = (s.size * (0.55 + 0.45 * t)).clamp(0.55, 2.3);
        // 柔光光晕
        stroke_dot(
            window,
            cx,
            cy,
            s.x,
            s.y,
            core_r * 2.1,
            hsla_rgba(r, g, b, alpha * 0.18),
        );
        // 拖尾：沿速度反方向衰减的 2 个小圆点，接近短促火星
        stroke_dot(
            window,
            cx,
            cy,
            s.x - s.vx * s.streak * 0.45,
            s.y - s.vy * s.streak * 0.45,
            core_r * 0.86,
            hsla_rgba(r, g, b, alpha * 0.58),
        );
        stroke_dot(
            window,
            cx,
            cy,
            s.x - s.vx * s.streak * 0.85,
            s.y - s.vy * s.streak * 0.85,
            core_r * 0.62,
            hsla_rgba(r, g, b, alpha * 0.30),
        );
        // 亮芯
        stroke_dot(window, cx, cy, s.x, s.y, core_r * 0.78, hsla_rgba(r, g, b, alpha));
    }
}

fn paint_progress_ring(
    window: &mut Window,
    cx: Pixels,
    cy: Pixels,
    frame: &PortalFrame,
) {
    let center = point(cx, cy);
    let track = if frame.dark {
        (52.0, 56.0, 70.0)
    } else {
        (217.0, 221.0, 232.0)
    };
    let ring_scale = outer_ring_scale(frame.phase, frame.progress);
    let ring_r = RING_R * ring_scale;
    stroke_arc(
        window,
        center,
        ring_r,
        0.0,
        TAU,
        5.0 * ring_scale,
        hsla_rgba(track.0, track.1, track.2, 0.72 * ring_scale),
    );
    if matches!(frame.phase, PortalPhase::Ready | PortalPhase::Confirm) {
        return;
    }
    let p = frame.progress.clamp(0.0, 1.0);
    if p <= 0.0015 {
        return;
    }
    let a0 = -std::f32::consts::FRAC_PI_2;
    let a1 = a0 + TAU * p;
    let done = frame.phase == PortalPhase::Done;
    // 外发光用单条宽弧，主体光带分段做火焰渐变，亮芯一条浅金细弧
    let (glow_w, glow_a) = if done { (20.0, 0.22) } else { (13.0, 0.15) };
    let glow_w = glow_w * ring_scale;
    stroke_arc(window, center, ring_r, a0, a1, glow_w, hsla_rgba(255.0, 130.0, 40.0, glow_a));
    if done {
        stroke_arc(window, center, ring_r, a0, a1, 28.0, hsla_rgba(255.0, 110.0, 30.0, 0.08));
    }
    stroke_gradient_arc(window, center, ring_r, a0, a1, 6.2 * ring_scale, 0.96);
    stroke_arc(
        window,
        center,
        ring_r,
        a0,
        a1,
        1.7 * ring_scale,
        hsla_rgba(255.0, 245.0, 219.0, 0.78),
    );
    // 进度端点光珠
    let tip_a = a0 + TAU * p;
    let tx = tip_a.cos() * ring_r;
    let ty = tip_a.sin() * ring_r;
    stroke_dot(window, cx, cy, tx, ty, 12.0, hsla_rgba(255.0, 120.0, 32.0, 0.10));
    stroke_dot(window, cx, cy, tx, ty, 7.0, hsla_rgba(255.0, 150.0, 48.0, 0.28));
    stroke_dot(window, cx, cy, tx, ty, 4.2, hsla_rgba(255.0, 225.0, 155.0, 0.85));
    stroke_dot(window, cx, cy, tx, ty, 2.1, hsla_rgba(255.0, 251.0, 233.0, 1.0));
}

/// 将传送门整帧画到悬浮窗透明画布上（圆心为窗口中心）
pub(crate) fn paint(window: &mut Window, frame: &PortalFrame, cx: Pixels, cy: Pixels) {
    // 内圈保持全透明，不再绘制半透明玻璃底
    paint_pulse_rings(window, cx, cy, frame);
    paint_orbit(window, cx, cy, frame);
    paint_progress_ring(window, cx, cy, frame);
    paint_blades(window, cx, cy, frame);
    paint_sparks(window, cx, cy, frame);
}
