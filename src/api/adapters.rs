//! Service-specific wire formats share the bounded SSE reader and HTTP client.
use super::*;

#[derive(Default, PartialEq, Eq, Clone, Copy)]
pub(super) enum Dialect {
    #[default]
    Completions,
    Responses,
    Messages,
}
impl From<Chat> for Dialect {
    fn from(chat: Chat) -> Self {
        match chat {
            Chat::OpenAI => Self::Responses,
            Chat::Anthropic => Self::Messages,
            _ => Self::Completions,
        }
    }
}
impl Api {
    pub(super) fn authorized(
        &self,
        s: &Settings,
        chat: Chat,
        method: Method,
        path: &str,
    ) -> Result<RequestBuilder> {
        ensure!(
            !s.offline || !chat.cloud(),
            "Разрешены только локальные модели. Облачные сервисы отключены"
        );
        let base = match chat {
            Chat::Off => bail!("Чат выключен"),
            Chat::Groq => return self.groq(method, path),
            Chat::OpenRouter => ROUTER.to_owned(),
            Chat::OpenAI => "https://api.openai.com/v1".into(),
            Chat::Anthropic => "https://api.anthropic.com/v1".into(),
            Chat::Gemini => "https://generativelanguage.googleapis.com/v1beta/openai".into(),
            Chat::Vercel => "https://ai-gateway.vercel.sh/v1".into(),
            Chat::Kimi => "https://api.moonshot.ai/v1".into(),
            Chat::Qwen => format!("https://{}/compatible-mode/v1", s.direct.qwen_host()?),
            Chat::Ollama => format!("http://127.0.0.1:{}/v1", s.ollama_port),
            Chat::Local => format!("http://127.0.0.1:{}/v1", s.local_port),
        };
        let mut request = self.client.request(method, format!("{base}/{path}"));
        if let Some(service) = chat.service() {
            #[cfg(test)]
            if let Some(port) = self.groq_test_port {
                return Ok(self
                    .client
                    .request(
                        if path == "models" {
                            Method::GET
                        } else {
                            Method::POST
                        },
                        format!("http://127.0.0.1:{port}/{path}"),
                    )
                    .bearer_auth("fixture"));
            }
            let key = service.read()?;
            if chat == Chat::Anthropic {
                let mut value = reqwest::header::HeaderValue::from_str(&key)
                    .context("Проверьте ключ Claude")?;
                value.set_sensitive(true);
                request = request
                    .header("x-api-key", value)
                    .header("anthropic-version", "2023-06-01");
            } else {
                request = request.bearer_auth(key)
            }
        } else if chat == Chat::Ollama && path != "models" {
            request = request.timeout(OLLAMA_INFERENCE_TIMEOUT);
        }
        Ok(request)
    }

    // Only explicitly selected, already resident local weights may be released.
    pub async fn release_model(&self, port: u16, model: &str) -> Result<String> {
        ensure!(
            !model.is_empty() && !model.to_lowercase().contains("cloud"),
            "Выберите локальную модель"
        );
        let base = format!("http://127.0.0.1:{port}/api");
        let value = read_json(self.client.get(format!("{base}/ps"))).await?;
        let loaded = value["models"]
            .as_array()
            .context("Ollama не вернула список моделей")?
            .iter()
            .any(|m| {
                (m["name"] == model || m["model"] == model)
                    && m["remote_host"].as_str().unwrap_or("").is_empty()
            });
        if !loaded {
            return Ok("Модель с таким точным именем не загружена".into());
        }
        let reply = read_json(
            self.client
                .post(format!("{base}/generate"))
                .json(&json!({"model":model,"stream":false,"keep_alive":0})),
        )
        .await?;
        ensure!(
            reply["done"] == true && reply["done_reason"] == "unload",
            "Ollama не подтвердила выгрузку"
        );
        Ok("Ollama подтвердила выгрузку".into())
    }
}
pub(super) fn body(s: &Settings, mut messages: Vec<Value>, limit: u32) -> Result<Value> {
    let dialect = Dialect::from(s.chat);
    if dialect == Dialect::Completions {
        return Ok(chat_body(s, messages, limit));
    }
    let system = messages.remove(0)["content"].take();
    for m in &mut messages {
        if let Some(parts) = m["content"].as_array_mut() {
            for part in parts {
                if part["type"] == "image_url" {
                    let url = part["image_url"]["url"].take();
                    if dialect == Dialect::Responses {
                        *part = json!({"type":"input_image","image_url":url});
                    } else {
                        let data = url
                            .as_str()
                            .and_then(|s| s.strip_prefix("data:image/jpeg;base64,"))
                            .context("Нужен JPEG")?;
                        *part = json!({"type":"image","source":{"type":"base64","media_type":"image/jpeg","data":data}});
                    }
                } else if dialect == Dialect::Responses {
                    part["type"] = json!("input_text")
                }
            }
        }
    }
    let mut body = json!({"model":s.chat_model(),"stream":true});
    if dialect == Dialect::Responses {
        body["store"] = json!(false);
        body["instructions"] = system;
        body["input"] = Value::Array(messages);
        body["max_output_tokens"] = json!(limit);
    } else {
        body["system"] = system;
        body["messages"] = Value::Array(messages);
        body["max_tokens"] = json!(limit);
    }
    Ok(body)
}
impl Dialect {
    pub(super) fn consume(self, v: &Value, text: &mut String) -> Result<bool> {
        let kind = v["type"].as_str().context("Неизвестное событие модели")?;
        match (self, kind) {
            (Self::Responses, "response.output_text.delta") => {
                text.push_str(v["delta"].as_str().context("Пустая часть ответа")?)
            }
            (Self::Responses, "response.completed") => {
                ensure!(
                    v["response"]["status"] == "completed",
                    "Ответ модели не завершён"
                );
                return Ok(true);
            }
            (Self::Messages, "content_block_delta") if v["delta"]["type"] == "text_delta" => text
                .push_str(
                    v["delta"]["text"]
                        .as_str()
                        .context("Пустая часть сообщения")?,
                ),
            (Self::Messages, "message_delta") => ensure!(
                matches!(
                    v["delta"]["stop_reason"].as_str(),
                    None | Some("end_turn" | "stop_sequence")
                ),
                "Сообщение не завершено"
            ),
            (Self::Messages, "message_stop") => return Ok(true),
            (_, "error" | "response.failed" | "response.incomplete" | "response.refusal.delta") => {
                bail!("Поток прерван сервисом")
            }
            _ if kind.contains("function_call")
                || v["item"]["type"] == "function_call"
                || v["content_block"]["type"] == "tool_use"
                || v["delta"]["type"] == "input_json_delta" =>
            {
                bail!("Инструменты в этом адаптере отключены")
            }
            _ => {}
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_streams_reject_unfinished_tool_and_failure_events() {
        for (dialect, line) in [
            (
                Dialect::Responses,
                json!({"type":"response.completed","response":{"status":"incomplete"}}),
            ),
            (
                Dialect::Responses,
                json!({"type":"response.function_call_arguments.delta"}),
            ),
            (
                Dialect::Messages,
                json!({"type":"message_delta","delta":{"stop_reason":"max_tokens"}}),
            ),
            (
                Dialect::Messages,
                json!({"type":"content_block_start","content_block":{"type":"tool_use"}}),
            ),
        ] {
            let mut parser = StreamText {
                dialect,
                ..Default::default()
            };
            assert!(parser.feed(format!("data: {line}\n").as_bytes()).is_err());
            assert!(!parser.done && parser.call.is_none());
        }
    }
    #[test]
    fn native_sse_handles_arbitrary_utf8_boundaries() {
        let stream="data: {\"type\":\"response.output_text.delta\",\"delta\":\"Да\"}\r\n\r\ndata: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\"}}\n";
        let mut parser = StreamText {
            dialect: Dialect::Responses,
            ..Default::default()
        };
        let mut answer = String::new();
        for part in stream.as_bytes().chunks(1) {
            answer.push_str(&parser.feed(part).unwrap())
        }
        assert!(parser.done && answer == "Да");
    }
}
