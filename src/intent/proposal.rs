//! A model may propose a plan. Only the UI can approve it, and only the
//! existing Windows command executor can act on it.
use super::{parse, valid_chain, Action, TOOLS};
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};

pub const NAME: &str = "propose_windows_actions";
const VOLUME: &str = "set volume";
const APP: &str = "open app";

pub fn schema() -> Value {
    let mut commands: Vec<_> = TOOLS
        .iter()
        .filter(|tool| !matches!(tool.action, Action::Volume(_)))
        .map(|tool| tool.en)
        .collect();
    commands.extend([VOLUME, APP]);
    json!({
        "type":"function",
        "function":{
            "name": NAME,
            "description":"Propose 1-4 Windows actions for review. Use exact command names. Browser and scroll actions must be alone. Use open app only for a named Windows app outside the list. Never supply paths, arguments, URLs, shell commands or invented names.",
            "parameters":{
                "type":"object", "additionalProperties":false, "required":["steps"],
                "properties":{"steps":{
                    "type":"array","minItems":1,"maxItems":4,
                    "items":{
                        "type":"object", "additionalProperties":false, "required":["command"],
                        "properties":{
                            "command":{"type":"string","enum":commands},
                            "percent":{"type":"integer","minimum":0,"maximum":100,"description":"Only for set volume, absolute percent."},
                            "app":{"type":"string","description":"Only for open app. Copy the application name verbatim from the current request."}
                        }
                    }
                }}
            }
        }
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    steps: Vec<Step>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    command: String,
    percent: Option<u8>,
    app: Option<String>,
}

impl Step {
    fn action(self, question: &str) -> Option<Action> {
        match (self.command.as_str(), self.percent, self.app) {
            (VOLUME, Some(n @ 0..=100), None) => Some(Action::Volume(n)),
            (APP, None, Some(name)) => {
                let name = name.trim().to_lowercase();
                let query = question.to_lowercase();
                if !query.match_indices(&name).any(|(i, _)| {
                    !query[..i].ends_with(char::is_alphanumeric)
                        && !query[i + name.len()..].starts_with(char::is_alphanumeric)
                }) {
                    return None;
                }
                match parse(&format!("open {name}"))? {
                    Action::FindApp(q) if q == name => Some(Action::FindApp(q)),
                    _ => None,
                }
            }
            (command, None, None) => TOOLS
                .iter()
                .find(|tool| tool.en == command && !matches!(tool.action, Action::Volume(_)))
                .map(|tool| tool.action.clone()),
            _ => None,
        }
    }
}

pub fn decode(name: &str, args: &str, question: &str) -> Result<Vec<Action>> {
    const INVALID: &str =
        "План не прошёл проверку. Уточните команду или выберите пример в «Командах».";
    ensure!(name == NAME && args.len() <= 4096, INVALID);
    let plan: Proposal = serde_json::from_str(args).context(INVALID)?;
    ensure!((1..=4).contains(&plan.steps.len()), INVALID);
    let actions = plan
        .steps
        .into_iter()
        .map(|step| step.action(question))
        .collect::<Option<Vec<_>>>()
        .context(INVALID)?;
    ensure!(valid_chain(&actions), INVALID);
    Ok(actions)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_complete_catalog_proposals_survive() {
        let args = |steps: Value| json!({"steps":steps}).to_string();
        let ok = args(json!([{"command":"open calculator"},{"command":"set volume","percent":35}]));
        assert_eq!(
            decode(NAME, &ok, "калькулятор и 35%").unwrap(),
            [Action::App("Calculator"), Action::Volume(35)]
        );
        assert!(decode("execute", &ok, "x").is_err());
        let app = args(json!([{"command":"open app","app":"VS Code"}]));
        assert_eq!(
            decode(NAME, &app, "Запустишь VS Code?").unwrap(),
            [Action::FindApp("vs code".into())]
        );
        assert!(decode(NAME, &app, "Запустишь xVS Code?").is_err());
        for steps in [
            json!([]),
            json!([{"command":"open calculator"},{"command":"delete"}]),
            json!([{"command":"open app","app":"../run"}]),
            json!([{"command":"set volume","percent":101}]),
            json!([{"command":"mute","percent":99}]),
            json!([{"command":"mute","extra":true}]),
            json!([{"command":"new tab"},{"command":"mute"}]),
            json!(vec![json!({"command":"mute"}); 5]),
        ] {
            assert!(decode(NAME, &args(steps), "../run").is_err());
        }
    }
}
