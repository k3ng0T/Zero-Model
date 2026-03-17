use eframe::egui;
use std::time::{Duration, Instant};

enum TextChunk {
    Normal(String),
    Bold(String),
    Italic(String),
}

struct JarvisOverlay {
    messages: Vec<String>,
    displayed: Vec<String>,
    char_index: usize,
    last_char_time: Instant,
    last_message_time: Option<Instant>,
}

impl JarvisOverlay {
    fn new() -> Self {
        Self {
            messages: vec![String::from("lorem ipsum dolor sit amet, consectetur adipiscing elit. sed do eiusmod tempor incididunt ut labore et dolore magna aliqua.")],
            displayed: vec![String::new()],
            char_index: 0,
            last_char_time: Instant::now(),
            last_message_time: None,
        }
    }
    fn setup_fonts(ctx: &egui::Context) {
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert(
            "Inter".to_owned(),
            egui::FontData::from_static(include_bytes!("../assets/JetBrainsMono-Regular.ttf")).into(),
        );
        fonts.families
            .get_mut(&egui::FontFamily::Proportional)
            .unwrap()
            .insert(0, "Inter".to_owned());
        ctx.set_fonts(fonts);
    }
}

impl eframe::App for JarvisOverlay {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.char_index < self.messages[0].len() {
            if self.last_char_time.elapsed() > Duration::from_millis(30) {
                self.char_index += 1;
                self.displayed[0] = self.messages[0][..self.char_index].to_string();
                self.last_char_time = Instant::now();
                self.last_message_time = Some(Instant::now());
            }
        }

        if let Some(t) = self.last_message_time {
            if t.elapsed() > Duration::from_secs(5) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
        }

        let my_frame = egui::containers::Frame {
            fill: egui::Color32::from_rgba_premultiplied(255, 255, 255, 220),
            corner_radius: egui::CornerRadius::same(8),
            inner_margin: egui::Margin::same(12),
            ..Default::default()
        };

        egui::Window::new("kinny")
            .title_bar(false)
            .resizable(false)
            .fixed_pos([1700.0, 20.0])
            .fixed_size([200.0, 100.0])
            .frame(my_frame)
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new("Kinny")
                        .color(egui::Color32::from_rgb(255, 0, 127))
                        .size(12.0)
                        .strong()
                );
                ui.separator();
                ui.label(
                egui::RichText::new(&self.displayed[0])
                    .color(egui::Color32::BLACK)
                    .size(14.0)
                );
});

        ctx.request_repaint_after(Duration::from_millis(30));
    }
}  // ← закрываем impl eframe::App

fn main() {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_transparent(true)
            .with_decorations(false)
            .with_always_on_top()
            .with_fullscreen(true),
        ..Default::default()
    };

    eframe::run_native(
        "Kinny Overlay",
        options,
        Box::new(|cc| {
            JarvisOverlay::setup_fonts(&cc.egui_ctx);
            Ok(Box::new(JarvisOverlay::new()))
        }),
    ).unwrap();
}