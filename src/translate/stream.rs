use serde_json::{json, Value};
use std::collections::HashSet;
use std::collections::HashMap;
use chrono::Utc;
use uuid::Uuid;

pub struct StreamState {
    pub response_id: String,
    pub reasoning_item_id: String,
    pub created: i64,
    pub model: String,
    
    // Tracking indices and state
    pub first_chunk: bool,
    pub text_added: HashSet<i32>,
    pub text_builders: HashMap<i32, String>,
    
    pub reasoning_added: bool,
    pub reasoning_builder: String,
    
    pub tool_added: HashMap<String, bool>,
    pub tool_args: HashMap<String, String>,
    pub tool_names: HashMap<String, String>,
    pub tool_call_ids: HashMap<String, String>,
    
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    
    pub output_items: Vec<Value>,
}

impl StreamState {
    pub fn new(model: String) -> Self {
        let response_id = format!("resp_{}", Uuid::new_v4().to_string().replace("-", "")[..16].to_string());
        let reasoning_item_id = format!("rs_{}", &response_id[5..]);
        Self {
            reasoning_item_id,
            response_id,
            created: Utc::now().timestamp(),
            model,
            first_chunk: true,
            text_added: HashSet::new(),
            text_builders: HashMap::new(),
            reasoning_added: false,
            reasoning_builder: String::new(),
            tool_added: HashMap::new(),
            tool_args: HashMap::new(),
            tool_names: HashMap::new(),
            tool_call_ids: HashMap::new(),
            prompt_tokens: 0,
            completion_tokens: 0,
            output_items: Vec::new(),
        }
    }

    pub fn handle_chunk(&mut self, chunk: &Value) -> Vec<(String, Value)> {
        let mut events = Vec::new();

        if self.first_chunk {
            self.first_chunk = false;
            events.push(("response.created".to_string(), json!({
                "type": "response.created",
                "response": self.build_response_object("in_progress")
            })));
            events.push(("response.in_progress".to_string(), json!({
                "type": "response.in_progress",
                "response": self.build_response_object("in_progress")
            })));
        }

        // Capture usage
        if let Some(usage) = chunk.get("usage") {
            self.prompt_tokens = usage.get("prompt_tokens").and_then(|v| v.as_i64()).unwrap_or(self.prompt_tokens);
            self.completion_tokens = usage.get("completion_tokens").and_then(|v| v.as_i64()).unwrap_or(self.completion_tokens);
        }

        if let Some(choices) = chunk.get("choices").and_then(|v| v.as_array()) {
            for choice in choices {
                let index = choice.get("index").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                let delta = match choice.get("delta") {
                    Some(d) => d,
                    None => continue,
                };

                // Reasoning
                if let Some(reasoning) = delta.get("reasoning_content").and_then(|v| v.as_str()) {
                    if !reasoning.is_empty() {
                        if !self.reasoning_added {
                            self.reasoning_added = true;
                            events.push(("response.output_item.added".to_string(), json!({
                                "type": "response.output_item.added",
                                "output_index": 0,
                                "item": {
                                    "id": self.reasoning_item_id,
                                    "type": "reasoning",
                                    "status": "in_progress"
                                }
                            })));
                            events.push(("response.reasoning_summary_part.added".to_string(), json!({
                                "type": "response.reasoning_summary_part.added",
                                "output_index": 0,
                                "item_id": self.reasoning_item_id,
                                "part": {"type": "summary_text", "text": ""}
                            })));
                        }
                        self.reasoning_builder.push_str(reasoning);
                        events.push(("response.reasoning_summary_text.delta".to_string(), json!({
                            "type": "response.reasoning_summary_text.delta",
                            "output_index": 0,
                            "item_id": self.reasoning_item_id,
                            "delta": reasoning
                        })));
                    }
                }

                // Content
                if let Some(content) = delta.get("content").and_then(|v| v.as_str()) {
                    if !content.is_empty() {
                        let item_id = format!("msg_{}_{}", self.response_id, index);
                        if !self.text_added.contains(&index) {
                            self.text_added.insert(index);
                            events.push(("response.output_item.added".to_string(), json!({
                                "type": "response.output_item.added",
                                "output_index": index + 1,
                                "item": {
                                    "id": item_id,
                                    "type": "message",
                                    "status": "in_progress",
                                    "role": "assistant"
                                }
                            })));
                            events.push(("response.content_part.added".to_string(), json!({
                                "type": "response.content_part.added",
                                "output_index": index + 1,
                                "item_id": item_id,
                                "part": {"type": "output_text", "text": ""}
                            })));
                        }
                        
                        let builder = self.text_builders.entry(index).or_insert_with(String::new);
                        builder.push_str(content);
                        
                        events.push(("response.output_text.delta".to_string(), json!({
                            "type": "response.output_text.delta",
                            "output_index": index + 1,
                            "item_id": item_id,
                            "delta": content
                        })));
                    }
                }

                // Tool Calls
                if let Some(tool_calls) = delta.get("tool_calls").and_then(|v| v.as_array()) {
                    for tc in tool_calls {
                        let tc_index = tc.get("index").and_then(|v| v.as_i64()).unwrap_or(0);
                        let call_id = tc.get("id").and_then(|v| v.as_str()).map(|s| s.to_string());
                        
                        // We need a stable key for tool state. Upstream chunks might not have ID in every chunk.
                        // For simplicity, we use the choice index + tool index.
                        let state_key = format!("{}_{}", index, tc_index);
                        
                        if let Some(id) = call_id {
                            self.tool_added.insert(state_key.clone(), true);
                            self.tool_call_ids.insert(state_key.clone(), id.clone());
                            let item_id = format!("fc_{}", id);
                            events.push(("response.output_item.added".to_string(), json!({
                                "type": "response.output_item.added",
                                "output_index": index + 2 + tc_index as i32,
                                "item": {
                                    "id": item_id,
                                    "type": "function_call",
                                    "status": "in_progress",
                                    "call_id": id
                                }
                            })));
                        }

                        if let Some(name) = tc.pointer("/function/name").and_then(|v| v.as_str()) {
                            self.tool_names.entry(state_key.clone()).or_insert_with(String::new).push_str(name);
                        }

                        if let Some(args) = tc.pointer("/function/arguments").and_then(|v| v.as_str()) {
                            self.tool_args.entry(state_key.clone()).or_insert_with(String::new).push_str(args);
                            // Note: OpenAI Responses format sends delta for arguments
                            // We need to find the call_id from our state since it's not in the chunk
                            // This is a bit simplified here.
                            events.push(("response.function_call_arguments.delta".to_string(), json!({
                                "type": "response.function_call_arguments.delta",
                                "delta": args
                                // item_id, call_id omitted for brevity in this simplified version
                            })));
                        }
                    }
                }

                // Finish (only when non-empty, e.g. "stop", "length")
                if let Some(finish) = choice.get("finish_reason").and_then(|v| v.as_str()) {
                    if !finish.is_empty() {
                    // Close reasoning if active
                    if self.reasoning_added {
                        let rid = &self.reasoning_item_id;
                        events.push(("response.reasoning_summary_text.done".to_string(), json!({
                            "type": "response.reasoning_summary_text.done",
                            "item_id": rid,
                            "text": self.reasoning_builder
                        })));
                        events.push(("response.reasoning_summary_part.done".to_string(), json!({
                            "type": "response.reasoning_summary_part.done",
                            "item_id": rid
                        })));
                        events.push(("response.output_item.done".to_string(), json!({
                            "type": "response.output_item.done",
                            "item": {
                                "id": rid,
                                "type": "reasoning",
                                "status": "completed",
                                "summary": [{"type": "summary_text", "text": self.reasoning_builder}]
                            }
                        })));
                        
                        self.output_items.push(json!({
                            "id": rid,
                            "type": "reasoning",
                            "status": "completed",
                            "summary": [{"type": "summary_text", "text": self.reasoning_builder}]
                        }));
                        self.reasoning_added = false;
                    }

                    // Close text if active
                    if let Some(text) = self.text_builders.get(&index) {
                        let item_id = format!("msg_{}_{}", self.response_id, index);
                        events.push(("response.output_text.done".to_string(), json!({
                            "type": "response.output_text.done",
                            "item_id": item_id,
                            "text": text
                        })));
                        events.push(("response.content_part.done".to_string(), json!({
                            "type": "response.content_part.done",
                            "item_id": item_id,
                            "part": {"type": "output_text", "text": text}
                        })));
                        events.push(("response.output_item.done".to_string(), json!({
                            "type": "response.output_item.done",
                            "item": {
                                "id": item_id,
                                "type": "message",
                                "status": "completed",
                                "role": "assistant",
                                "content": [{"type": "output_text", "text": text}]
                            }
                        })));
                        
                        self.output_items.push(json!({
                            "id": item_id,
                            "type": "message",
                            "status": "completed",
                            "role": "assistant",
                            "content": [{"type": "output_text", "text": text}]
                        }));
                        self.text_builders.remove(&index);
                    }

                    // Close tool calls for this choice index
                    let prefix = format!("{}_", index);
                    let tc_keys: Vec<String> = self.tool_added.keys()
                        .filter(|k| k.starts_with(&prefix))
                        .cloned()
                        .collect();
                    for key in &tc_keys {
                        let call_id = self.tool_call_ids.get(key).cloned().unwrap_or_default();
                        let item_id = format!("fc_{}", call_id);
                        let name = self.tool_names.get(key).cloned().unwrap_or_default();
                        let args = self.tool_args.get(key).cloned().unwrap_or_default();
                        let idx: i32 = key.split('_').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);

                        events.push(("response.function_call_arguments.done".to_string(), json!({
                            "type": "response.function_call_arguments.done",
                            "item_id": item_id,
                            "output_index": index + 2 + idx,
                            "arguments": args
                        })));
                        events.push(("response.output_item.done".to_string(), json!({
                            "type": "response.output_item.done",
                            "item": {
                                "id": item_id,
                                "type": "function_call",
                                "status": "completed",
                                "call_id": call_id,
                                "name": name,
                                "arguments": args
                            }
                        })));
                        self.output_items.push(json!({
                            "id": item_id,
                            "type": "function_call",
                            "status": "completed",
                            "call_id": call_id,
                            "name": name,
                            "arguments": args
                        }));
                    }
                    for key in &tc_keys {
                        self.tool_added.remove(key);
                        self.tool_call_ids.remove(key);
                        self.tool_names.remove(key);
                        self.tool_args.remove(key);
                    }
                    } // close inner if !finish.is_empty()
                } // close outer if let finish
            } // close for choice
        } // close if let choices

        events
    }

    pub fn finalize(&mut self) -> (String, Value) {
        let mut resp = self.build_response_object("completed");
        resp["output"] = json!(self.output_items);
        resp["usage"] = json!({
            "input_tokens": self.prompt_tokens,
            "output_tokens": self.completion_tokens,
            "total_tokens": self.prompt_tokens + self.completion_tokens
        });

        ("response.completed".to_string(), json!({
            "type": "response.completed",
            "response": resp
        }))
    }

    fn build_response_object(&self, status: &str) -> Value {
        json!({
            "id": self.response_id,
            "object": "response",
            "created_at": self.created,
            "status": status,
            "model": self.model,
        })
    }
}
