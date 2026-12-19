//! 界面用的手绘矢量小图标（纳西妲风格：草绿线条 + 叶片元素）。
//!
//! 为什么不用 emoji：本项目的主题字体（simhei / msyh）对 Dingbats、部分符号覆盖
//! 不全，缺字形时会渲染成小方块；emoji 还会随系统字体版本变样。全部用 `painter`
//! 画几何线段，尺寸/颜色跟着主题走，任何机器上长得一样。
//!
//! 这套图形沿用自 nahidacpp_rust 控制台的手绘图标目录，这里补了
//! 对话 / 文件夹 / 手机 / 盾牌四个本项目需要的图标。

use eframe::egui;
use egui::Color32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    // ---- 左侧导航 / 页内页签
    Home,
    Chat,
    Folder,
    Phone,
    Plug,
    Cloud,
    Shield,
    Gear,
    // ---- 卡片标题
    Sprout,
    Doc,
    Signal,
    Wave,
    Key,
    Lock,
    Rocket,
    Monitor,
    Info,
    Link,
    Ban,
    Check,
    Play,
}

/// 绘制单个图标：`rect` 为图标外接框，`color` 为描边/填充色。
pub fn paint(painter: &egui::Painter, rect: egui::Rect, icon: Icon, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    if s <= 1.0 {
        return;
    }
    let st = egui::Stroke::new((s * 0.09).clamp(1.1_f32, 1.9_f32), color);
    let pt = |dx: f32, dy: f32| egui::pos2(c.x + dx * s, c.y + dy * s);
    let line = |a: egui::Pos2, b: egui::Pos2| painter.line_segment([a, b], st);
    let poly = |pts: Vec<egui::Pos2>, closed: bool| {
        if closed {
            painter.add(egui::Shape::closed_line(pts, st));
        } else {
            painter.add(egui::Shape::line(pts, st));
        }
    };
    match icon {
        Icon::Home => {
            poly(vec![pt(-0.40, -0.02), pt(0.0, -0.38), pt(0.40, -0.02)], false);
            poly(
                vec![pt(-0.30, -0.02), pt(-0.30, 0.38), pt(0.30, 0.38), pt(0.30, -0.02)],
                false,
            );
            painter.rect_stroke(
                egui::Rect::from_center_size(pt(0.0, 0.22), egui::vec2(0.14 * s, 0.16 * s)),
                0.02 * s,
                st,
            );
        }
        Icon::Chat => {
            // 对话气泡：圆角矩形 + 左下小尾巴 + 三个点
            painter.rect_stroke(
                egui::Rect::from_center_size(pt(0.0, -0.06), egui::vec2(0.62 * s, 0.46 * s)),
                0.12 * s,
                st,
            );
            poly(
                vec![pt(-0.18, 0.17), pt(-0.18, 0.30), pt(-0.04, 0.17)],
                false,
            );
            for dx in [-0.14, 0.0, 0.14] {
                painter.circle_filled(pt(dx, -0.06), 0.032 * s, color);
            }
        }
        Icon::Folder => {
            // 文件夹：背面标签 + 正面圆角矩形
            poly(
                vec![
                    pt(-0.34, -0.16),
                    pt(-0.12, -0.16),
                    pt(-0.04, -0.28),
                    pt(0.34, -0.28),
                    pt(0.34, -0.20),
                    pt(-0.34, -0.20),
                ],
                false,
            );
            painter.rect_stroke(
                egui::Rect::from_center_size(pt(0.0, 0.08), egui::vec2(0.68 * s, 0.44 * s)),
                0.07 * s,
                st,
            );
        }
        Icon::Phone => {
            painter.rect_stroke(
                egui::Rect::from_center_size(c, egui::vec2(0.36 * s, 0.68 * s)),
                0.09 * s,
                st,
            );
            line(pt(-0.07, 0.26), pt(0.07, 0.26));
            line(pt(0.0, -0.28), pt(0.0, -0.24));
        }
        Icon::Plug => {
            line(pt(-0.13, -0.38), pt(-0.13, -0.20));
            line(pt(0.13, -0.38), pt(0.13, -0.20));
            painter.rect_stroke(
                egui::Rect::from_min_max(pt(-0.26, -0.20), pt(0.26, 0.16)),
                0.08 * s,
                st,
            );
            line(pt(0.0, 0.16), pt(0.0, 0.28));
            line(pt(-0.16, 0.28), pt(0.16, 0.28));
        }
        Icon::Cloud => {
            painter.circle_filled(pt(-0.16, 0.02), 0.17 * s, color);
            painter.circle_filled(pt(0.06, -0.06), 0.20 * s, color);
            painter.circle_filled(pt(0.24, 0.06), 0.14 * s, color);
            painter.rect_filled(
                egui::Rect::from_center_size(pt(0.04, 0.14), egui::vec2(0.48 * s, 0.20 * s)),
                0.08 * s,
                color,
            );
        }
        Icon::Shield => {
            poly(
                vec![
                    pt(0.0, -0.38),
                    pt(0.28, -0.26),
                    pt(0.28, 0.02),
                    pt(0.0, 0.36),
                    pt(-0.28, 0.02),
                    pt(-0.28, -0.26),
                    pt(0.0, -0.38),
                ],
                false,
            );
            // 中间一片叶子，和安全页的「纳西妲」气质对上
            paint_leaf(painter, pt(0.0, -0.10), 0.20 * s, -1.2, color);
        }
        Icon::Gear => {
            painter.circle_stroke(c, 0.18 * s, st);
            painter.circle_stroke(c, 0.06 * s, st);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::TAU / 8.0 + 0.2;
                let (sn, cs) = a.sin_cos();
                line(
                    egui::pos2(c.x + cs * 0.25 * s, c.y + sn * 0.25 * s),
                    egui::pos2(c.x + cs * 0.37 * s, c.y + sn * 0.37 * s),
                );
            }
        }
        Icon::Sprout => {
            line(pt(0.0, 0.38), pt(0.0, -0.02));
            paint_leaf(painter, pt(-0.02, -0.02), 0.34 * s, -2.2, color);
            paint_leaf(painter, pt(0.02, -0.14), 0.30 * s, -0.55, color);
        }
        Icon::Doc => {
            let rr = egui::Rect::from_center_size(c, egui::vec2(0.52 * s, 0.70 * s));
            painter.rect_stroke(rr, 0.08 * s, st);
            for i in 0..3 {
                let y = c.y + (i as f32 - 0.5) * 0.15 * s;
                line(egui::pos2(c.x - 0.18 * s, y), egui::pos2(c.x + 0.18 * s, y));
            }
        }
        Icon::Signal => {
            painter.circle_filled(pt(0.0, 0.16), 0.05 * s, color);
            for r in [0.18_f32, 0.30, 0.42] {
                let mut pts = Vec::with_capacity(12);
                for k in 0..=10 {
                    let a = -std::f32::consts::FRAC_PI_2 + (k as f32 / 10.0 - 0.5) * 2.0;
                    pts.push(egui::pos2(c.x + a.sin() * r * s, c.y + 0.16 * s - a.cos() * r * s));
                }
                poly(pts, false);
            }
        }
        Icon::Wave => {
            for (i, h) in [0.14_f32, 0.30, 0.42, 0.24].iter().enumerate() {
                let x = c.x + (i as f32 - 1.5) * 0.17 * s;
                painter.rect_filled(
                    egui::Rect::from_center_size(egui::pos2(x, c.y), egui::vec2(0.09 * s, h * s)),
                    0.045 * s,
                    color,
                );
            }
        }
        Icon::Key => {
            painter.circle_stroke(pt(-0.14, 0.0), 0.14 * s, st);
            line(pt(0.0, 0.0), pt(0.34, 0.0));
            line(pt(0.20, 0.0), pt(0.20, 0.12));
            line(pt(0.30, 0.0), pt(0.30, 0.10));
        }
        Icon::Lock => {
            painter.rect_stroke(
                egui::Rect::from_center_size(pt(0.0, 0.12), egui::vec2(0.52 * s, 0.40 * s)),
                0.08 * s,
                st,
            );
            poly(
                vec![pt(-0.18, -0.06), pt(-0.18, -0.20), pt(0.0, -0.34), pt(0.18, -0.20), pt(0.18, -0.06)],
                false,
            );
            painter.circle_filled(pt(0.0, 0.10), 0.05 * s, color);
        }
        Icon::Rocket => {
            // 起飞：机身 + 尾焰
            poly(
                vec![pt(0.0, -0.40), pt(0.18, -0.10), pt(0.12, 0.18), pt(-0.12, 0.18), pt(-0.18, -0.10), pt(0.0, -0.40)],
                false,
            );
            painter.circle_filled(pt(0.0, -0.08), 0.055 * s, color);
            line(pt(-0.12, 0.18), pt(-0.20, 0.34));
            line(pt(0.12, 0.18), pt(0.20, 0.34));
        }
        Icon::Monitor => {
            painter.rect_stroke(
                egui::Rect::from_center_size(pt(0.0, -0.08), egui::vec2(0.66 * s, 0.46 * s)),
                0.06 * s,
                st,
            );
            line(pt(0.0, 0.15), pt(0.0, 0.26));
            line(pt(-0.18, 0.30), pt(0.18, 0.30));
        }
        Icon::Info => {
            painter.circle_stroke(c, 0.34 * s, st);
            painter.circle_filled(pt(0.0, -0.18), 0.045 * s, color);
            line(pt(0.0, -0.04), pt(0.0, 0.20));
        }
        Icon::Link => {
            // 两个扣环：左/右各一段圆弧 + 中间连线
            let r = 0.22 * s;
            for (sx, dir) in [(-1.0_f32, 1.0_f32), (1.0, -1.0)] {
                let cx = sx * 0.12 * s;
                let st_ = 0.6;
                let mut pts = Vec::with_capacity(12);
                for k in 0..=10 {
                    let a = dir * (st_ + 0.9 * k as f32 / 10.0);
                    pts.push(egui::pos2(c.x + cx + a.cos() * r, c.y + a.sin() * r));
                }
                poly(pts, false);
            }
            line(pt(-0.06, 0.0), pt(0.06, 0.0));
        }
        Icon::Ban => {
            painter.circle_stroke(c, 0.34 * s, st);
            line(pt(-0.22, -0.22), pt(0.22, 0.22));
        }
        Icon::Check => {
            poly(vec![pt(-0.26, 0.02), pt(-0.06, 0.22), pt(0.28, -0.20)], false);
        }
        Icon::Play => {
            painter.add(egui::Shape::convex_polygon(
                vec![pt(-0.18, -0.28), pt(0.30, 0.0), pt(-0.18, 0.28)],
                color,
                egui::Stroke::NONE,
            ));
        }
    }
}

/// 一片叶子（纳西妲的草元素纹样）：两段三次贝塞尔拼成闭合叶形。
fn paint_leaf(
    painter: &egui::Painter,
    center: egui::Pos2,
    r: f32,
    angle: f32,
    color: Color32,
) {
    let w = r * 0.50;
    let tip = rot(center, 0.0, -r, angle);
    let l1 = rot(center, -w, -r * 0.42, angle);
    let l2 = rot(center, -w, -r * 0.05, angle);
    painter.add(egui::epaint::CubicBezierShape::from_points_stroke(
        [tip, l1, l2, center],
        true,
        color,
        egui::epaint::PathStroke::new(0.0_f32, Color32::TRANSPARENT),
    ));
    let r1 = rot(center, w, -r * 0.05, angle);
    let r2 = rot(center, w, -r * 0.42, angle);
    painter.add(egui::epaint::CubicBezierShape::from_points_stroke(
        [center, r1, r2, tip],
        true,
        color,
        egui::epaint::PathStroke::new(0.0_f32, Color32::TRANSPARENT),
    ));
}

fn rot(center: egui::Pos2, dx: f32, dy: f32, angle: f32) -> egui::Pos2 {
    let (s, c) = angle.sin_cos();
    egui::pos2(center.x + dx * c - dy * s, center.y + dx * s + dy * c)
}