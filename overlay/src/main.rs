use eframe::egui;
use std::time::{Duration, Instant};

enum TextChunk {
    Normal(String),
    Bold(String),
    Italic(String),
}

fn parse_text(input: &str) -> Vec<TextChunk> {
    let mut chunks = Vec::new();
    let mut remaining = input;

    while !remaining.is_empty() {
        if let Some(start) = remaining.find("[b]") {
            let i_start = remaining.find("[i]").unwrap_or(usize::MAX);
            if start < i_start {
                if start > 0 {
                    chunks.push(TextChunk::Normal(remaining[..start].to_string()));
                }
                remaining = &remaining[start + 3..];
                if let Some(end) = remaining.find("[/b]") {
                    chunks.push(TextChunk::Bold(remaining[..end].to_string()));
                    remaining = &remaining[end + 4..];
                } else {
                    chunks.push(TextChunk::Normal(remaining.to_string()));
                    break;
                }
                continue;
            }
        }
        if let Some(start) = remaining.find("[i]") {
            if start > 0 {
                chunks.push(TextChunk::Normal(remaining[..start].to_string()));
            }
            remaining = &remaining[start + 3..];
            if let Some(end) = remaining.find("[/i]") {
                chunks.push(TextChunk::Italic(remaining[..end].to_string()));
                remaining = &remaining[end + 4..];
            } else {
                chunks.push(TextChunk::Normal(remaining.to_string()));
                break;
            }
        } else if let Some(start) = remaining.find("[b]") {
            if start > 0 {
                chunks.push(TextChunk::Normal(remaining[..start].to_string()));
            }
            remaining = &remaining[start + 3..];
            if let Some(end) = remaining.find("[/b]") {
                chunks.push(TextChunk::Bold(remaining[..end].to_string()));
                remaining = &remaining[end + 4..];
            } else {
                chunks.push(TextChunk::Normal(remaining.to_string()));
                break;
            }
        } else {
            chunks.push(TextChunk::Normal(remaining.to_string()));
            break;
        }
    }
    chunks
}

struct JarvisOverlay {
    messages: Vec<String>,
    displayed: Vec<String>,
    char_index: usize,
    total_chars: usize,
    last_char_time: Instant,
    last_message_time: Option<Instant>,
}

impl JarvisOverlay {
    fn new() -> Self {
        let args: Vec<String> = std::env::args().collect();
        let initial_message = if args.len() > 1 {
            args[1].clone()
        } else {
            String::from("Kinny is ready...")
        };
        let total_chars = initial_message.chars().count();
        Self {
            messages: vec![initial_message],
            displayed: vec![String::new()],
            char_index: 0,
            total_chars,
            last_char_time: Instant::now(),
            last_message_time: None,
        }
    }

    fn setup_fonts(ctx: &egui::Context) {
        let mut fonts = egui::FontDefinitions::default();

        fonts.font_data.insert(
            "JetBrains-Regular".to_owned(),
            egui::FontData::from_static(include_bytes!("../assets/JetBrainsMono-Regular.ttf")).into(),
        );
        fonts.font_data.insert(
            "JetBrains-Bold".to_owned(),
            egui::FontData::from_static(include_bytes!("../assets/JetBrainsMono-Bold.ttf")).into(),
        );
        fonts.font_data.insert(
            "JetBrains-Italic".to_owned(),
            egui::FontData::from_static(include_bytes!("../assets/JetBrainsMono-Italic.ttf")).into(),
        );

        fonts.families
            .get_mut(&egui::FontFamily::Proportional)
            .unwrap()
            .insert(0, "JetBrains-Regular".to_owned());

        fonts.families
            .entry(egui::FontFamily::Name("Bold".into()))
            .or_default()
            .push("JetBrains-Bold".to_owned());

        fonts.families
            .entry(egui::FontFamily::Name("Italic".into()))
            .or_default()
            .push("JetBrains-Italic".to_owned());

        ctx.set_fonts(fonts);
    }
}

impl eframe::App for JarvisOverlay {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.char_index < self.total_chars {
            if self.last_char_time.elapsed() > Duration::from_millis(15) {
                self.char_index += 1;
                self.displayed[0] = self.messages[0]
                    .chars()
                    .take(self.char_index)
                    .collect::<String>();
                self.last_char_time = Instant::now();
                self.last_message_time = Some(Instant::now());
            }
        }
        if self.char_index >= self.total_chars && self.last_message_time.is_none() {
            self.last_message_time = Some(Instant::now());
        }

        if let Some(t) = self.last_message_time {
            if t.elapsed() > Duration::from_secs(3) {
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
                ui.horizontal_wrapped(|ui| {
                    let chunks = parse_text(&self.displayed[0]);
                    for chunk in chunks {
                        match chunk {
                            TextChunk::Normal(t) => {
                                ui.label(egui::RichText::new(t).color(egui::Color32::BLACK).size(14.0));
                            }
                            TextChunk::Bold(t) => {
                                ui.label(egui::RichText::new(t)
                                    .color(egui::Color32::BLACK)
                                    .size(14.0)
                                    .family(egui::FontFamily::Name("Bold".into())));
                            }
                            TextChunk::Italic(t) => {
                                ui.label(egui::RichText::new(t)
                                    .color(egui::Color32::BLACK)
                                    .size(14.0)
                                    .family(egui::FontFamily::Name("Italic".into())));
                            }
                        }
                    }
                });
            });

        ctx.request_repaint_after(Duration::from_millis(30));
    }
}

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