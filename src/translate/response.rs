use serde_json::{json, Value};
use chrono::Utc;
use uuid::Uuid;

pub fn convert_non_stream_response(
    original_request: &Value,
    chat_completion: &Value,
) -> Value {
    let mut resp = json!({
        "id": "",
        "object": "response",
        "created_at": 0,
        "status": "completed",
        "background": false,
        "error": null,
        "incomplete_details": null,
        "output": []
    });

    let id = chat_completion.get("id").and_then(|v| v.as_str()).map(|s| s.to_string()).unwrap_or_else(|| {
        format!("resp_{}", Uuid::new_v4().to_string().replace("-", "")[..16].to_string())
    });
    resp["id"] = json!(id);

    let created = chat_completion.get("created").and_then(|v| v.as_i64()).unwrap_or_else(|| Utc::now().timestamp());
    resp["created_at"] = json!(created);

    // Echo request fields
    echo_request_fields(original_request, chat_completion, &mut resp);

    let mut outputs = Vec::new();

    // Reasoning
    let reasoning_content = chat_completion.pointer("/choices/0/message/reasoning_content").and_then(|v| v.as_str());
    if let Some(reasoning) = reasoning_content {
        let rid = if id.starts_with("resp_") { &id[5..] } else { &id };
        outputs.push(json!({
            "id": format!("rs_{}", rid),
            "type": "reasoning",
            "encrypted_content": "",
            "summary": [
                {
                    "type": "summary_text",
                    "text": reasoning
                }
            ]
        }));
    }

    // Choices
    if let Some(choices) = chat_completion.get("choices").and_then(|v| v.as_array()) {
        for (i, choice) in choices.iter().enumerate() {
            if let Some(msg) = choice.get("message") {
                // Text
                if let Some(content) = msg.get("content").and_then(|v| v.as_str()) {
                    if !content.is_empty() {
                        outputs.push(json!({
                            "id": format!("msg_{}_{}", id, i),
                            "type": "message",
                            "status": "completed",
                            "role": "assistant",
                            "content": [
                                {
                                    "type": "output_text",
                                    "text": content,
                                    "annotations": [],
                                    "logprobs": []
                                }
                            ]
                        }));
                    }
                }

                // Tool calls
                if let Some(tool_calls) = msg.get("tool_calls").and_then(|v| v.as_array()) {
                    for tc in tool_calls {
                        let call_id = tc.get("id").and_then(|v| v.as_str()).unwrap_or("");
                        let name = tc.pointer("/function/name").and_then(|v| v.as_str()).unwrap_or("");
                        let args = tc.pointer("/function/arguments").and_then(|v| v.as_str()).unwrap_or("");
                        outputs.push(json!({
                            "id": format!("fc_{}", call_id),
                            "type": "function_call",
                            "status": "completed",
                            "call_id": call_id,
                            "name": name,
                            "arguments": args
                        }));
                    }
                }
            }
        }
    }

    resp["output"] = json!(outputs);

    // Usage
    if let Some(usage) = chat_completion.get("usage") {
        let mut resp_usage = json!({});
        if let Some(it) = usage.get("prompt_tokens") {
            resp_usage["input_tokens"] = it.clone();
            if let Some(ct) = usage.pointer("/prompt_tokens_details/cached_tokens") {
                 resp_usage["input_tokens_details"] = json!({"cached_tokens": ct});
            }
        }
        if let Some(ot) = usage.get("completion_tokens") {
            resp_usage["output_tokens"] = ot.clone();
            if let Some(rt) = usage.pointer("/output_tokens_details/reasoning_tokens") {
                resp_usage["output_tokens_details"] = json!({"reasoning_tokens": rt});
            }
        }
        if let Some(tt) = usage.get("total_tokens") {
            resp_usage["total_tokens"] = tt.clone();
        }
        resp["usage"] = resp_usage;
    }

    resp
}

fn echo_request_fields(req: &Value, res: &Value, out: &mut Value) {
    let fields = [
        "instructions", "max_output_tokens", "max_tool_calls", "model",
        "parallel_tool_calls", "previous_response_id", "prompt_cache_key",
        "reasoning", "safety_identifier", "service_tier", "store",
        "temperature", "text", "tool_choice", "tools", "top_logprobs",
        "top_p", "truncation", "user", "metadata"
    ];

    for field in fields {
        if let Some(v) = req.get(field) {
            out[field] = v.clone();
        } else if field == "max_output_tokens" {
            if let Some(v) = req.get("max_tokens") {
                out["max_output_tokens"] = v.clone();
            }
        } else if field == "model" && out.get("model").is_none() {
            if let Some(v) = res.get("model") {
                out["model"] = v.clone();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_non_stream_conversion() {
        let req = json!({
            "model": "gpt-4o",
            "instructions": "help me"
        });
        let res = json!({
            "id": "chatcmpl-123",
            "object": "chat.completion",
            "created": 1677652288,
            "model": "gpt-4o-2024-05-13",
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": "Hello!",
                    "reasoning_content": "Thinking..."
                },
                "finish_reason": "stop"
            }],
            "usage": {
                "prompt_tokens": 9,
                "completion_tokens": 12,
                "total_tokens": 21
            }
        });

        let result = convert_non_stream_response(&req, &res);

        assert_eq!(result["id"], "chatcmpl-123");
        assert_eq!(result["instructions"], "help me");
        assert_eq!(result["model"], "gpt-4o");
        
        let output = result["output"].as_array().unwrap();
        assert_eq!(output.len(), 2);
        assert_eq!(output[0]["type"], "reasoning");
        assert_eq!(output[1]["type"], "message");
        assert_eq!(output[1]["content"][0]["text"], "Hello!");
        
        assert_eq!(result["usage"]["input_tokens"], 9);
        assert_eq!(result["usage"]["output_tokens"], 12);
    }
}
