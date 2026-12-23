//! Per-request evidence. Never put typed field values in the step journal.
use super::*;

pub(super) const MAX_REPLANS: usize = 2;

#[derive(Default)]
pub(super) struct Plan {
    executed: Vec<(String, String)>,
    changes: Vec<String>,
    watch: Option<controls::Watch>,
    unverified: bool,
}

fn key(step: &Step) -> String {
    step.target()
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
fn operation(step: &Step) -> &'static str {
    match step {
        Step::Press { .. } => "Нажатие",
        Step::Toggle { .. } => "Переключение",
        Step::Select { .. } => "Выбор",
        Step::Fill { .. } => "Заполнение",
        _ => "Подсказка",
    }
}
impl Plan {
    pub(super) fn check(&self, job: &Job) -> Result<()> {
        ensure!(job.active(), "Задача отменена");
        if let Some(watch) = &self.watch {
            watch.check()?
        }
        Ok(())
    }
    pub(super) fn authorize(&self, step: &Step, goal: &str) -> Result<()> {
        ensure!(
            self.executed.len() < MAX_STEPS,
            "Предел {MAX_STEPS} действий. Проверьте результат."
        );
        let name = step.target().context("Нет цели")?;
        ensure!(
            !controls::sensitive(name),
            "Важное или защищённое действие. Выполните его вручную."
        );
        ensure!(
            !self.executed.iter().any(|(target, _)| *target == key(step)),
            "Модель повторила действие. Проверьте результат вручную."
        );
        if let Step::Fill { value, .. } = step {
            ensure!(
                goal.contains(value.as_str()) && !controls::protected_text(value),
                "Вводить можно только обычный текст из текущей просьбы. Секретные поля недоступны."
            );
        }
        Ok(())
    }
    pub(super) fn replan(&mut self, step: &Step) -> Result<()> {
        ensure!(
            self.changes.len() < MAX_REPLANS,
            "Цель продолжает меняться. Проверьте окно и уточните задачу."
        );
        self.changes.push(key(step));
        Ok(())
    }
    pub(super) fn record(&mut self, step: &Step, watch: Option<controls::Watch>) -> String {
        self.watch = watch;
        let status = if matches!(step, Step::Press { .. }) {
            self.unverified = true;
            "запрос передан, результат требует проверки"
        } else {
            "состояние подтверждено Windows"
        };
        let n = self.executed.len() + 1;
        let report = format!("Шаг {n} · {} · {status}", operation(step));
        self.executed.push((key(step), report.clone()));
        report
    }
    pub(super) fn context(&self, goal: &str, previous: &Option<crate::session::History>) -> String {
        serde_json::json!({
            "user_goal":goal,
            "previous_question_and_answer":previous.as_ref().and_then(|h|h.last()),
            "earlier_exchanges":previous.as_ref().map(|h|&h[..h.len().saturating_sub(1)]),
            "acknowledged_steps":self.executed,
            "targets_changed_before_dispatch":self.changes,
        })
        .to_string()
    }
    pub(super) fn summary(&self, text: String) -> String {
        if self.executed.is_empty() {
            format!("Действий не было. {text}")
        } else if self.unverified {
            format!("Нажатие передано Windows. Достижение цели проверьте в окне.\nОценка модели — {text}")
        } else {
            format!("Windows подтвердила изменения элементов. Оценка модели — {text}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plan_bounds_revisions_steps_and_repeated_targets() {
        let mut plan = Plan::default();
        let step = Step::Press {
            name: "Next".into(),
        };
        for _ in 0..MAX_REPLANS {
            plan.replan(&step).unwrap()
        }
        assert!(plan.replan(&step).is_err());
        plan.record(&step, None);
        assert!(plan
            .authorize(
                &Step::Toggle {
                    name: "  NEXT ".into()
                },
                ""
            )
            .is_err());
        assert!(plan.summary("ok".into()).contains("проверьте"));
        for i in 1..MAX_STEPS {
            let s = Step::Select {
                name: format!("item {i}"),
            };
            plan.authorize(&s, "").unwrap();
            plan.record(&s, None);
        }
        assert!(plan
            .authorize(
                &Step::Press {
                    name: "More".into()
                },
                ""
            )
            .is_err());
    }
    #[test]
    fn fill_is_literal_and_journal_never_copies_field_contents() {
        let mut p = Plan::default();
        let s = Step::Fill {
            name: "Поиск".into(),
            value: "Синий карандаш".into(),
        };
        assert!(p.authorize(&s, "найди зелёный карандаш").is_err());
        p.authorize(&s, "найди Синий карандаш").unwrap();
        let log = p.record(&s, None);
        assert!(!log.contains("Синий"));
        assert!(!p.context("", &None).contains("Синий"));
    }
}
