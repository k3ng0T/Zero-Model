use super::*;
use crate::{api::Api, config::Settings};

fn fixture() -> (App, Context) {
    let ctx = Context::default();
    let mut app = App::new(
        ctx.clone(),
        Api::new().unwrap(),
        tokio::runtime::Handle::current(),
    );
    app.cfg = Settings {
        chat: Chat::Ollama,
        speech: Speech::Whisper,
        offline: true,
        ..Default::default()
    };
    app.draft = app.cfg.clone();
    app.warning.clear();
    app.tray = true;
    (app, ctx)
}

fn render(app: &mut App, ctx: &Context, size: Vec2, events: Vec<Event>) -> FullOutput {
    ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events,
            ..Default::default()
        },
        |ctx| app.interface(ctx),
    )
}

fn visible(frame: &FullOutput, label: &str) -> Rect {
    frame
        .shapes
        .iter()
        .find_map(|shape| {
            let Shape::Text(text) = &shape.shape else {
                return None;
            };
            let rect = text.visual_bounding_rect();
            (text.galley.text() == label && shape.clip_rect.expand(1.).contains_rect(rect))
                .then_some(rect)
        })
        .unwrap_or_else(|| panic!("Missing or clipped label: {label}"))
}

#[tokio::test]
async fn home_and_settings_fit_and_keep_draft() {
    for size in [vec2(570., 490.), vec2(820., 680.)] {
        let (mut app, ctx) = fixture();
        let frame = render(&mut app, &ctx, size, vec![]);
        for label in [
            "Zero Model",
            "Настройки",
            "Команды",
            "Экран",
            "Диктовка",
            "Спросить",
            "Live",
            "Задачи и заметки",
        ] {
            visible(&frame, label);
        }
        assert!(visible(&frame, "Zero Model").right() < visible(&frame, "Экран").left());
        app.recording = true;
        app.mode = Some(Mode::Dictate);
        let frame = render(&mut app, &ctx, size, vec![]);
        visible(&frame, "Стоп · Esc");
        visible(&frame, "Закончить запись");
        app.cancel();
        app.config_open = true;
        app.draft.dictate_key = 'T';
        let frame = render(&mut app, &ctx, size, vec![]);
        visible(&frame, "Сохранить");
        let pos = visible(&frame, "Диагностика").center();
        assert!((pos.y - visible(&frame, "Общие").center().y).abs() < 4.);
        let click = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        render(
            &mut app,
            &ctx,
            size,
            vec![Event::PointerMoved(pos), click(true)],
        );
        let frame = render(&mut app, &ctx, size, vec![click(false)]);
        for label in ["Диагностика и память", "Замерить процесс", "Экспорт JSON"]
        {
            visible(&frame, label);
        }
        assert_eq!(app.draft.dictate_key, 'T');
        assert_ne!(app.cfg.dictate_key, 'T');
        assert!(
            !app.recording && !app.screen.connected && app.screen.stream.is_none() && !app.allow
        );
    }
}
