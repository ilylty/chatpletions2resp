use serde_json::{json, Value};

pub fn convert_responses_to_chat_completions(
    model_name: &str,
    raw_json: &Value,
    stream: bool,
) -> Value {
    let mut out = json!({
        "model": model_name,
        "messages": [],
        "stream": stream,
    });

    if let Some(max_tokens) = raw_json.get("max_output_tokens").and_then(|v| v.as_i64()) {
        out["max_tokens"] = json!(max_tokens);
    }

    if let Some(parallel) = raw_json.get("parallel_tool_calls").and_then(|v| v.as_bool()) {
        out["parallel_tool_calls"] = json!(parallel);
    }

    if let Some(instructions) = raw_json.get("instructions").and_then(|v| v.as_str()) {
        let system_msg = json!({
            "role": "system",
            "content": instructions
        });
        if let Some(messages) = out["messages"].as_array_mut() {
            messages.push(system_msg);
        }
    }

    convert_input_to_messages(raw_json, &mut out);

    convert_tools(raw_json, &mut out);

    if let Some(reasoning) = raw_json
        .pointer("/reasoning/effort")
        .and_then(|v| v.as_str())
    {
        out["reasoning_effort"] = json!(reasoning.to_lowercase().trim());
    }

    if let Some(tool_choice) = raw_json.get("tool_choice") {
        out["tool_choice"] = tool_choice.clone();
    }

    out
}

fn convert_input_to_messages(raw_json: &Value, out: &mut Value) {
    let input = match raw_json.get("input") {
        Some(v) => v,
        None => return,
    };

    if let Some(input_str) = input.as_str() {
        let msg = json!({
            "role": "user",
            "content": input_str
        });
        if let Some(messages) = out["messages"].as_array_mut() {
            messages.push(msg);
        }
        return;
    }

    let items = match input.as_array() {
        Some(a) => a,
        None => return,
    };

    let output_call_ids: std::collections::HashSet<String> = items
        .iter()
        .filter(|item| item.get("type").and_then(|v| v.as_str()) == Some("function_call_output"))
        .filter_map(|item| {
            item.get("call_id")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
        })
        .collect();

    let mut pending_tool_calls: Vec<Value> = Vec::new();
    let mut pending_tool_call_ids: Vec<String> = Vec::new();
    let mut awaiting_tool_outputs: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    let mut deferred_messages: Vec<Value> = Vec::new();

    for item in items {
        let item_type = item
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or_else(|| {
                if item.get("role").is_some() {
                    "message"
                } else {
                    ""
                }
            });

        if item_type != "function_call" && !pending_tool_calls.is_empty() {
            flush_pending_tool_calls(
                &mut pending_tool_calls,
                &mut pending_tool_call_ids,
                &mut awaiting_tool_outputs,
                out,
            );
        }

        match item_type {
            "message" | "" => {
                let msg = convert_message_item(item);
                append_regular_message(
                    msg,
                    &awaiting_tool_outputs,
                    &output_call_ids,
                    &mut deferred_messages,
                    out,
                );
            }
            "function_call" => {
                let tool_call = convert_function_call_item(item);
                pending_tool_calls.push(tool_call);
                if let Some(call_id) = item.get("call_id").and_then(|v| v.as_str()) {
                    let trimmed = call_id.trim().to_string();
                    if !trimmed.is_empty() {
                        pending_tool_call_ids.push(trimmed);
                    }
                }
            }
            "function_call_output" => {
                let tool_msg = convert_function_call_output(item);
                let call_id = item
                    .get("call_id")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                if let Some(messages) = out["messages"].as_array_mut() {
                    messages.push(tool_msg);
                }
                if !call_id.is_empty() {
                    awaiting_tool_outputs.remove(&call_id);
                }
                if awaiting_tool_outputs.is_empty() && !deferred_messages.is_empty() {
                    flush_deferred_messages(&mut deferred_messages, out);
                }
            }
            _ => {}
        }
    }

    flush_pending_tool_calls(
        &mut pending_tool_calls,
        &mut pending_tool_call_ids,
        &mut awaiting_tool_outputs,
        out,
    );
    flush_deferred_messages(&mut deferred_messages, out);
}

fn convert_message_item(item: &Value) -> Value {
    let mut role = item
        .get("role")
        .and_then(|v| v.as_str())
        .unwrap_or("user")
        .to_string();
    if role == "developer" {
        role = "user".to_string();
    }

    let mut message = json!({
        "role": role,
        "content": [],
    });

    if let Some(content) = item.get("content").and_then(|v| v.as_array()) {
        for content_item in content {
            let content_type = content_item
                .get("type")
                .and_then(|v| v.as_str())
                .unwrap_or("input_text");

            match content_type {
                "input_text" | "output_text" => {
                    let text = content_item
                        .get("text")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    if let Some(content_arr) = message["content"].as_array_mut() {
                        content_arr.push(json!({
                            "type": "text",
                            "text": text
                        }));
                    }
                }
                "input_image" => {
                    let image_url = content_item
                        .get("image_url")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    if let Some(content_arr) = message["content"].as_array_mut() {
                        content_arr.push(json!({
                            "type": "image_url",
                            "image_url": {"url": image_url}
                        }));
                    }
                }
                _ => {}
            }
        }
    } else if let Some(text) = item.get("content").and_then(|v| v.as_str()) {
        message["content"] = json!(text);
    }

    message
}

fn convert_function_call_item(item: &Value) -> Value {
    let mut tool_call = json!({
        "id": "",
        "type": "function",
        "function": {
            "name": "",
            "arguments": ""
        }
    });

    if let Some(call_id) = item.get("call_id").and_then(|v| v.as_str()) {
        tool_call["id"] = json!(call_id);
    }
    if let Some(name) = item.get("name").and_then(|v| v.as_str()) {
        tool_call["function"]["name"] = json!(name);
    }
    if let Some(arguments) = item.get("arguments").and_then(|v| v.as_str()) {
        tool_call["function"]["arguments"] = json!(arguments);
    }

    tool_call
}

fn convert_function_call_output(item: &Value) -> Value {
    let mut tool_msg = json!({
        "role": "tool",
        "tool_call_id": "",
        "content": ""
    });

    if let Some(call_id) = item.get("call_id").and_then(|v| v.as_str()) {
        tool_msg["tool_call_id"] = json!(call_id);
    }
    if let Some(output) = item.get("output").and_then(|v| v.as_str()) {
        tool_msg["content"] = json!(output);
    }

    tool_msg
}

fn flush_pending_tool_calls(
    pending: &mut Vec<Value>,
    pending_ids: &mut Vec<String>,
    awaiting: &mut std::collections::HashSet<String>,
    out: &mut Value,
) {
    if pending.is_empty() {
        return;
    }

    let assistant_msg = json!({
        "role": "assistant",
        "tool_calls": pending.clone()
    });

    if let Some(messages) = out["messages"].as_array_mut() {
        messages.push(assistant_msg);
    }

    for id in pending_ids.drain(..) {
        if !id.is_empty() {
            awaiting.insert(id);
        }
    }
    pending.clear();
}

fn append_regular_message(
    message: Value,
    awaiting: &std::collections::HashSet<String>,
    output_call_ids: &std::collections::HashSet<String>,
    deferred: &mut Vec<Value>,
    out: &mut Value,
) {
    if has_awaiting_tool_output(awaiting, output_call_ids) {
        deferred.push(message);
        return;
    }
    if let Some(messages) = out["messages"].as_array_mut() {
        messages.push(message);
    }
}

fn has_awaiting_tool_output(
    awaiting: &std::collections::HashSet<String>,
    output_call_ids: &std::collections::HashSet<String>,
) -> bool {
    awaiting.iter().any(|id| output_call_ids.contains(id))
}

fn flush_deferred_messages(deferred: &mut Vec<Value>, out: &mut Value) {
    for msg in deferred.drain(..) {
        if let Some(messages) = out["messages"].as_array_mut() {
            messages.push(msg);
        }
    }
}

fn convert_tools(raw_json: &Value, out: &mut Value) {
    let tools = match raw_json.get("tools").and_then(|v| v.as_array()) {
        Some(t) => t,
        None => return,
    };

    let mut chat_tools: Vec<Value> = Vec::new();

    for tool in tools {
        let tool_type = tool.get("type").and_then(|v| v.as_str());

        if let Some(t) = tool_type {
            if t != "function" && t != "" {
                continue;
            }
        }

        let mut chat_tool = json!({
            "type": "function",
            "function": {
                "name": "",
                "description": "",
                "parameters": {}
            }
        });

        if let Some(name) = tool.get("name").and_then(|v| v.as_str()) {
            chat_tool["function"]["name"] = json!(name);
        }
        if let Some(desc) = tool.get("description").and_then(|v| v.as_str()) {
            chat_tool["function"]["description"] = json!(desc);
        }
        if let Some(params) = tool.get("parameters") {
            chat_tool["function"]["parameters"] = params.clone();
        }

        chat_tools.push(chat_tool);
    }

    if !chat_tools.is_empty() {
        out["tools"] = json!(chat_tools);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_basic_message_conversion() {
        let input = json!({
            "model": "test-model",
            "instructions": "You are a helpful assistant",
            "input": [
                {"role": "user", "content": [{"type": "input_text", "text": "hello"}]}
            ]
        });

        let result = convert_responses_to_chat_completions("test-model", &input, false);

        assert_eq!(result["model"], "test-model");
        assert_eq!(result["stream"], false);

        let messages = result["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0]["role"], "system");
        assert_eq!(messages[0]["content"], "You are a helpful assistant");
        assert_eq!(messages[1]["role"], "user");
    }

    #[test]
    fn test_string_input() {
        let input = json!({
            "model": "test",
            "input": "hello world"
        });

        let result = convert_responses_to_chat_completions("test", &input, false);

        let messages = result["messages"].as_array().unwrap();
        assert_eq!(messages[0]["content"], "hello world");
    }

    #[test]
    fn test_tool_conversion() {
        let input = json!({
            "model": "test",
            "tools": [
                {
                    "type": "function",
                    "name": "get_weather",
                    "description": "Get weather",
                    "parameters": {"type": "object", "properties": {}}
                },
                {
                    "type": "web_search"
                }
            ]
        });

        let result = convert_responses_to_chat_completions("test", &input, false);

        let tools = result["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["function"]["name"], "get_weather");
    }

    #[test]
    fn test_max_output_tokens() {
        let input = json!({
            "model": "test",
            "max_output_tokens": 100
        });

        let result = convert_responses_to_chat_completions("test", &input, false);

        assert_eq!(result["max_tokens"], 100);
    }

    #[test]
    fn test_function_call_conversion() {
        let input = json!({
            "model": "test",
            "input": [
                {"type": "function_call", "call_id": "call_1", "name": "get_weather", "arguments": "{\"city\":\"Beijing\"}"},
                {"type": "function_call_output", "call_id": "call_1", "output": "Sunny"}
            ]
        });

        let result = convert_responses_to_chat_completions("test", &input, false);

        let messages = result["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0]["role"], "assistant");
        assert_eq!(messages[1]["role"], "tool");
    }

    #[test]
    fn test_reasoning_effort() {
        let input = json!({
            "model": "test",
            "reasoning": {"effort": "high"}
        });

        let result = convert_responses_to_chat_completions("test", &input, false);

        assert_eq!(result["reasoning_effort"], "high");
    }

    #[test]
    fn test_developer_role_remapped() {
        let input = json!({
            "model": "test",
            "input": [
                {"role": "developer", "content": [{"type": "input_text", "text": "code"}]}
            ]
        });

        let result = convert_responses_to_chat_completions("test", &input, false);

        let messages = result["messages"].as_array().unwrap();
        assert_eq!(messages[0]["role"], "user");
    }
}
