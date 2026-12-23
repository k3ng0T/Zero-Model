use eframe::egui::*;

pub(super) const BASE: Color32 = Color32::from_rgb(237, 243, 253);
pub(super) const INK: Color32 = Color32::from_rgb(32, 43, 73);
pub(super) const ACCENT: Color32 = Color32::from_rgb(54, 82, 196);
pub(super) const NOTE: Color32 = Color32::from_rgb(75, 91, 122);
pub(super) const WARN: Color32 = Color32::from_rgb(153, 64, 19);
pub(super) const BUTTON_HEIGHT: f32 = 34.;
pub(super) const PRIMARY: Color32 = Color32::from_rgb(78, 99, 129);
const EDGE: Color32 = Color32::from_rgb(187, 203, 228);

pub(super) fn frost(alpha: u8) -> Color32 {
    // Glow blends in gamma space. Keep the tint translucent even over pale colors.
    Color32::from_rgba_premultiplied(alpha, alpha, alpha, alpha)
}

pub fn style(ctx: &Context) {
    ctx.set_theme(Theme::Light);
    let mut style = (*ctx.style()).clone();
    let v = &mut style.visuals;
    *v = Visuals::light();
    v.panel_fill = BASE;
    v.window_fill = Color32::from_rgb(249, 251, 255);
    v.extreme_bg_color = frost(210);
    v.selection.bg_fill = Color32::from_rgb(209, 223, 240);
    v.selection.stroke = Stroke::new(1.5_f32, ACCENT);
    v.override_text_color = Some(INK);
    v.interact_cursor = Some(CursorIcon::PointingHand);
    let w = &mut v.widgets;
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, EDGE);
    w.noninteractive.fg_stroke.color = INK;
    w.inactive.weak_bg_fill = Color32::from_rgb(240, 244, 249);
    w.inactive.bg_fill = Color32::WHITE;
    w.hovered.weak_bg_fill = Color32::from_rgb(226, 234, 244);
    w.active.weak_bg_fill = v.selection.bg_fill;
    for widget in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        widget.corner_radius = 10.into();
        widget.fg_stroke = Stroke::new(1.6_f32, ACCENT);
        widget.bg_stroke = Stroke::new(1.0_f32, EDGE);
    }
    w.inactive.bg_stroke.color = Color32::from_black_alpha(28);
    w.hovered.bg_stroke.color = Color32::from_rgb(154, 171, 191);
    w.active.bg_stroke.color = PRIMARY;
    style.spacing.item_spacing = vec2(8., 9.);
    style.spacing.button_padding = vec2(10., 6.);
    style.spacing.interact_size.y = 29.;
    style.text_styles.get_mut(&TextStyle::Body).unwrap().size = 15.;
    style.text_styles.get_mut(&TextStyle::Button).unwrap().size = 14.;
    ctx.set_style(style);
}

// A small vertex grid gives the glass a soft tint without sampling the desktop.
pub(super) fn backdrop(ui: &Ui) {
    let rect = ui.max_rect();
    let mut mesh = Mesh::default();
    let colors = [
        [0xd3e7ff, 0xeaf3ff, 0xf7faff, 0xeeeaff, 0xe0ddff],
        [0xdfedff, 0xf2f7ff, 0xf5faff, 0xe8ecff, 0xe4e3ff],
        [0xc9edff, 0xe0f3ff, 0xe6f0ff, 0xd7e3ff, 0xe9defe],
        [0xcaf4f6, 0xdaf4fc, 0xe9f2ff, 0xeaeaff, 0xeee3ff],
        [0xccecfb, 0xe3f3ff, 0xf4f7ff, 0xeceeff, 0xdbdfff],
    ];
    for (y, row) in colors.iter().enumerate() {
        for (x, &rgb) in row.iter().enumerate() {
            let color = Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
            mesh.colored_vertex(rect.lerp_inside(vec2(x as f32 / 4., y as f32 / 4.)), color);
            if x > 0 && y > 0 {
                let i = (y * 5 + x) as u32;
                mesh.add_triangle(i - 6, i - 5, i);
                mesh.add_triangle(i - 6, i, i - 1);
            }
        }
    }
    ui.painter().add(mesh);
}

pub(super) fn glass_frame() -> Frame {
    Frame::new()
        .corner_radius(22)
        .fill(frost(136))
        .stroke(Stroke::new(1.0_f32, Color32::WHITE))
        .shadow(epaint::Shadow {
            offset: [0, 5],
            blur: 16,
            spread: 0,
            color: Color32::from_rgba_premultiplied(4, 6, 13, 22),
        })
        .inner_margin(16)
}

// Generate the layered wave once. The app stays idle between input events.
fn orb_texture(ctx: &Context) -> TextureHandle {
    let id = Id::new("kinny.orb");
    if let Some(handle) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return handle;
    }
    let mut image = ColorImage::new([256, 256], Color32::TRANSPARENT);
    for (i, pixel) in image.pixels.iter_mut().enumerate() {
        let x = (i % 256) as f32 / 127.5 - 1.;
        let y = (i / 256) as f32 / 127.5 - 1.;
        let r = x.hypot(y);
        if r > 1. {
            continue;
        }
        let blend = |a: Color32, b: Color32, t: f32| a.lerp_to_gamma(b, t.clamp(0., 1.));
        let white = Color32::WHITE;
        let mut c = blend(
            Color32::from_rgb(60, 210, 251),
            Color32::from_rgb(118, 75, 243),
            0.48 + x * 0.51 + y * 0.28,
        );
        let wave = y + 0.3 * (3.5 * x).sin();
        c = blend(
            c,
            white,
            0.54 * (-wave * 3.).clamp(0., 1.) + 0.28 * (-5. * (y + 0.64).abs()).exp(),
        );
        c = blend(
            c,
            Color32::from_rgb(33, 96, 230),
            0.75 * (1. - (wave - 0.12).abs() * 1.4),
        );
        c = blend(
            c,
            Color32::from_rgb(71, 228, 255),
            0.85 * ((y - 0.25 * (x * 4.).sin() - 0.16) * 2.),
        );
        c = blend(
            c,
            white,
            0.62 * r.powi(10) + 0.34 * (-90. * (r - 0.93).abs()).exp(),
        );
        *pixel = c;
    }
    let handle = ctx.load_texture("Kinny", image, TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, handle.clone()));
    handle
}

pub(super) fn orb(ui: &mut Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter();
    p.image(
        orb_texture(ui.ctx()).id(),
        rect,
        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
        Color32::WHITE,
    );
    for (i, h) in [0.13, 0.29, 0.44, 0.24, 0.12].iter().enumerate() {
        let center = rect.center() + vec2((i as f32 - 2.) * size * 0.092, 0.);
        p.rect_filled(
            Rect::from_center_size(center, vec2(size * 0.052, size * h)),
            6.,
            Color32::WHITE,
        );
    }
}

#[derive(Clone, Copy)]
pub(super) enum Icon {
    Mic,
    Chat,
    Live,
    Screen,
    Commands,
    Settings,
    Send,
    Tray,
}

impl Icon {
    fn paint(self, p: &Painter, center: Pos2, color: Color32) {
        let stroke = Stroke::new(1.45_f32, color);
        let at = |x, y| center + vec2(x, y) * 0.9;
        let line = |a, b| {
            p.line_segment([a, b], stroke);
        };
        let outline = |a, b, r| {
            p.rect_stroke(Rect::from_two_pos(a, b), r, stroke, StrokeKind::Middle);
        };
        match self {
            Self::Mic => {
                outline(at(-3., -8.), at(3., 2.), 3.);
                p.add(Shape::line(
                    vec![
                        at(-6., 0.),
                        at(-5., 3.),
                        at(-3., 5.),
                        at(3., 5.),
                        at(5., 3.),
                        at(6., 0.),
                    ],
                    stroke,
                ));
                line(at(0., 5.), at(0., 8.));
            }
            Self::Chat => {
                outline(at(-8., -7.), at(8., 5.), 5.);
                line(at(-3., 5.), at(-6., 8.));
                for x in [-4., 0., 4.] {
                    p.circle_filled(at(x, -1.), 1., color);
                }
            }
            Self::Live => {
                for (x, h) in [(-8., 2.), (-4., 5.), (0., 8.), (4., 4.), (8., 2.)] {
                    line(at(x, -h), at(x, h));
                }
            }
            Self::Screen => {
                outline(at(-8., -7.), at(8., 4.), 2.);
                line(at(0., 4.), at(0., 7.));
                line(at(-4., 7.), at(4., 7.));
            }
            Self::Commands => {
                line(at(-7., -5.), at(-2., 0.));
                line(at(-2., 0.), at(-7., 5.));
                line(at(0., 5.), at(7., 5.));
            }
            Self::Settings => {
                for (y, x) in [(-5., 3.), (0., -3.), (5., 2.)] {
                    line(at(-8., y), at(x - 2., y));
                    line(at(x + 2., y), at(8., y));
                    p.circle_stroke(at(x, y), 1.9, stroke);
                }
            }
            Self::Send | Self::Tray => {
                let sign = if matches!(self, Self::Send) { 1. } else { -1. };
                line(at(0., 7. * sign), at(0., -7. * sign));
                line(at(-6., -sign), at(0., -7. * sign));
                line(at(6., -sign), at(0., -7. * sign));
                if sign < 0. {
                    line(at(-7., 9.), at(7., 9.));
                }
            }
        }
    }
}

pub(super) fn pill(ui: &mut Ui, icon: Icon, text: &str, active: bool) -> Response {
    let label =
        ui.painter()
            .layout_no_wrap(text.into(), TextStyle::Button.resolve(ui.style()), INK);
    let width = if text.is_empty() {
        BUTTON_HEIGHT
    } else {
        44. + label.size().x
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, BUTTON_HEIGHT), Sense::click());
    let name = match icon {
        Icon::Tray => "В трей",
        Icon::Send => "Отправить",
        Icon::Settings => "Настройки",
        _ => text,
    };
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), name));
    let hot = response.hovered() || response.has_focus();
    let toolbar = matches!(
        icon,
        Icon::Screen | Icon::Commands | Icon::Settings | Icon::Tray
    );
    let bg = match (active, hot) {
        (true, true) => Color32::from_rgb(61, 80, 108),
        (true, false) => PRIMARY,
        (false, true) => frost(225),
        (false, false) if toolbar => frost(82),
        (false, false) => frost(138),
    };
    let fg = if active {
        Color32::WHITE
    } else {
        Color32::from_rgb(53, 68, 89)
    };
    let border = if response.has_focus() {
        PRIMARY
    } else if active || (toolbar && !hot) {
        Color32::TRANSPARENT
    } else {
        Color32::from_black_alpha(if hot { 32 } else { 18 })
    };
    let p = ui.painter();
    let radius = if text.is_empty() { 17. } else { 11. };
    p.rect(
        rect,
        radius,
        bg,
        Stroke::new(1.0_f32, border),
        StrokeKind::Inside,
    );
    icon.paint(
        p,
        if text.is_empty() {
            rect.center()
        } else {
            rect.left_center() + vec2(18., 0.)
        },
        fg,
    );
    if !text.is_empty() {
        p.galley_with_override_text_color(
            rect.left_center() + vec2(33., -label.size().y / 2.),
            label,
            fg,
        );
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}
