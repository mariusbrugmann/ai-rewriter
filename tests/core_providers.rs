//! Runs the real HTTP client against a local mock server and checks what goes over the wire.

use ai_rewriter::core::*;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::thread;

struct Req {
    path: String,
    headers: Vec<(String, String)>,
    body: serde_json::Value,
}
impl Req {
    fn header(&self, k: &str) -> Option<&str> {
        self.headers.iter().find(|(a, _)| a.eq_ignore_ascii_case(k)).map(|(_, v)| v.as_str())
    }
}

/// Serves the given (status, body) responses in order, one per connection.
fn mock(responses: Vec<(u16, String)>) -> (String, mpsc::Receiver<Req>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for (status, body) in responses {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = Vec::new();
            let mut tmp = [0u8; 4096];
            let (head_end, content_len) = loop {
                let n = s.read(&mut tmp).unwrap();
                buf.extend_from_slice(&tmp[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&buf[..pos]).to_string();
                    let cl = head.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap())).unwrap_or(0);
                    break (pos + 4, cl);
                }
            };
            while buf.len() < head_end + content_len {
                let n = s.read(&mut tmp).unwrap();
                buf.extend_from_slice(&tmp[..n]);
            }
            let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
            let mut lines = head.lines();
            let path = lines.next().unwrap().split_whitespace().nth(1).unwrap().to_string();
            let headers = lines.filter_map(|l| l.split_once(':').map(|(a, b)| (a.trim().to_string(), b.trim().to_string()))).collect();
            let req_body = serde_json::from_slice(&buf[head_end..head_end + content_len]).unwrap();
            tx.send(Req { path, headers, body: req_body }).unwrap();
            let resp = format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            s.write_all(resp.as_bytes()).unwrap();
        }
    });
    (base, rx)
}

fn cfg_for(provider: &str) -> Config {
    let mut c = Config::default();
    c.provider = provider.into();
    c.api_keys.insert(provider.into(), "  sk-test  ".into());
    c
}

/// The client honours HTTP(S)_PROXY like a browser would; tests talk to 127.0.0.1 directly.
fn no_proxy_env() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        for k in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"] {
            std::env::remove_var(k);
        }
    });
}

fn client(base: &str) -> Client {
    no_proxy_env();
    let mut c = Client::new();
    c.gemini_base = format!("{base}/v1beta/models/");
    c.openai_url = format!("{base}/v1/chat/completions");
    c.anthropic_url = format!("{base}/v1/messages");
    c
}

#[test]
fn gemini_request_shape_and_thought_parts_are_dropped() {
    let (base, rx) = mock(vec![(200, r#"{"candidates":[{"content":{"parts":[{"text":"secret reasoning","thought":true},{"text":"Hello"},{"text":" world."}]},"finishReason":"STOP"}]}"#.into())]);
    let out = client(&base).rewrite("hello wrold", "fix", &cfg_for("gemini")).unwrap();
    assert_eq!(out, "Hello world.");
    let r = rx.recv().unwrap();
    assert_eq!(r.path, "/v1beta/models/gemini-3.5-flash-lite:generateContent");
    assert_eq!(r.header("x-goog-api-key"), Some("sk-test"), "key is trimmed and sent as a header, not in the URL");
    let sys = r.body["systemInstruction"]["parts"][0]["text"].as_str().unwrap();
    assert_eq!(sys, format!("{SYSTEM_PROMPT} {}", style("fix").unwrap().instruction));
    assert_eq!(r.body["contents"][0]["role"], "user");
    assert_eq!(r.body["contents"][0]["parts"][0]["text"], "hello wrold");
}

#[test]
fn gemini_falls_back_to_next_model_only_on_404() {
    let (base, rx) = mock(vec![
        (404, r#"{"error":{"message":"models/gemini-3.5-flash-lite is not found"}}"#.into()),
        (200, r#"{"candidates":[{"content":{"parts":[{"text":"ok"}]}}]}"#.into()),
    ]);
    assert_eq!(client(&base).rewrite("some text", "rewrite", &cfg_for("gemini")).unwrap(), "ok");
    assert!(rx.recv().unwrap().path.contains("gemini-3.5-flash-lite"));
    assert!(rx.recv().unwrap().path.contains("gemini-3.8-flash"));

    // a custom model name is never silently swapped
    let (base, rx) = mock(vec![(404, r#"{"error":{"message":"nope"}}"#.into())]);
    let mut cfg = cfg_for("gemini");
    cfg.models.insert("gemini".into(), "my-own-model".into());
    let e = client(&base).rewrite("some text", "rewrite", &cfg).unwrap_err();
    assert_eq!(e.message, "That model name wasn't found. Check the model in Settings.");
    assert!(rx.recv().unwrap().path.contains("my-own-model"));

    // other errors do not trigger fallback
    let (base, _rx) = mock(vec![(429, "{}".into())]);
    let e = client(&base).rewrite("some text", "rewrite", &cfg_for("gemini")).unwrap_err();
    assert!(e.message.starts_with("Rate limit or quota"));
}

#[test]
fn gemini_blocked_or_cut_off_is_an_error_not_a_paste() {
    let (base, _rx) = mock(vec![(200, r#"{"candidates":[],"promptFeedback":{"blockReason":"SAFETY"}}"#.into())]);
    let e = client(&base).rewrite("some text", "rewrite", &cfg_for("gemini")).unwrap_err();
    assert!(e.message.contains("may have been blocked"));
    let (base, _rx) = mock(vec![(200, r#"{"candidates":[{"content":{"parts":[{"text":"half a sen"}]},"finishReason":"MAX_TOKENS"}]}"#.into())]);
    let e = client(&base).rewrite("some text", "rewrite", &cfg_for("gemini")).unwrap_err();
    assert!(e.message.contains("cut off"));
}

#[test]
fn openai_request_shape() {
    let (base, rx) = mock(vec![(200, r#"{"choices":[{"message":{"content":"\"Hi there\""},"finish_reason":"stop"}]}"#.into())]);
    let out = client(&base).rewrite("hi thre", "casual", &cfg_for("openai")).unwrap();
    assert_eq!(out, "Hi there", "wrapping quotes the model added are stripped");
    let r = rx.recv().unwrap();
    assert_eq!(r.path, "/v1/chat/completions");
    assert_eq!(r.header("authorization"), Some("Bearer sk-test"));
    assert_eq!(r.body["model"], "gpt-4o-mini");
    assert_eq!(r.body["messages"][0]["role"], "system");
    assert_eq!(r.body["messages"][1]["content"], "hi thre");

    let (base, _rx) = mock(vec![(200, r#"{"choices":[{"message":{"content":"part"},"finish_reason":"length"}]}"#.into())]);
    assert!(client(&base).rewrite("x y z", "rewrite", &cfg_for("openai")).unwrap_err().message.contains("cut off"));
}

#[test]
fn anthropic_request_shape() {
    let (base, rx) = mock(vec![(200, r#"{"content":[{"type":"text","text":"Better "},{"type":"tool_use","id":"x"},{"type":"text","text":"text."}],"stop_reason":"end_turn"}"#.into())]);
    let out = client(&base).rewrite("bad txt", "professional", &cfg_for("anthropic")).unwrap();
    assert_eq!(out, "Better text.");
    let r = rx.recv().unwrap();
    assert_eq!(r.path, "/v1/messages");
    assert_eq!(r.header("x-api-key"), Some("sk-test"));
    assert_eq!(r.header("anthropic-version"), Some("2023-06-01"));
    assert_eq!(r.body["model"], "claude-haiku-5-5");
    assert_eq!(r.body["max_tokens"], 16_000);
    assert_eq!(r.body["messages"][0]["content"], "bad txt");

    let (base, _rx) = mock(vec![(200, r#"{"content":[{"type":"text","text":"cut"}],"stop_reason":"max_tokens"}"#.into())]);
    assert!(client(&base).rewrite("x y z", "rewrite", &cfg_for("anthropic")).unwrap_err().message.contains("cut off"));
}

#[test]
fn http_errors_become_actionable_messages() {
    let cases: Vec<(u16, &str, &str)> = vec![
        (401, "{}", "Your API key was rejected. Check it in Settings."),
        (403, "{}", "Your API key was rejected. Check it in Settings."),
        (403, r#"{"error":{"message":"Country not supported"}}"#, "The AI service refused the request. Country not supported"),
        (400, r#"{"error":{"message":"API key not valid. Please pass a valid API key."}}"#, "Your API key was rejected. Check it in Settings."),
        (404, "{}", "That model name wasn't found. Check the model in Settings."),
        (429, "{}", "Rate limit or quota reached for this API key. Wait a moment, or check your plan with the provider."),
        (503, "oops", "The AI service is having trouble right now. Try again in a moment."),
        (400, r#"{"error":{"message":"Something else"}}"#, "The AI service returned an error (400). Something else"),
        (418, "plain text body", "The AI service returned an error (418). plain text body"),
    ];
    for (status, body, want) in cases {
        let (base, _rx) = mock(vec![(status, body.to_string())]);
        let e = client(&base).rewrite("some text", "rewrite", &cfg_for("openai")).unwrap_err();
        assert_eq!(e.message, want, "status {status}");
    }
}

#[test]
fn unreachable_server_and_garbage_replies() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    drop(l); // nothing listening any more
    let e = client(&base).rewrite("some text", "rewrite", &cfg_for("openai")).unwrap_err();
    assert_eq!(e.message, "Couldn't reach the internet. Check your connection.");

    let (base, _rx) = mock(vec![(200, "<html>not json</html>".into())]);
    let e = client(&base).rewrite("some text", "rewrite", &cfg_for("openai")).unwrap_err();
    assert_eq!(e.message, "The AI sent back something unreadable. Try again.");
}

#[test]
fn input_validation_happens_before_any_network_call() {
    no_proxy_env();
    let c = Client::new(); // default endpoints: must never be contacted here
    let cfg = cfg_for("openai");
    assert_eq!(c.rewrite("   \n", "fix", &cfg).unwrap_err().message, "There's no text to rewrite.");
    let long = "a".repeat(8001);
    assert_eq!(c.rewrite(&long, "fix", &cfg).unwrap_err().message, "That's too long to rewrite in one go (limit 8,000 characters).");
    let mut nokey = cfg.clone();
    nokey.api_keys.insert("openai".into(), "   ".into());
    assert_eq!(c.rewrite("hello", "fix", &nokey).unwrap_err().message, "Add your API key in Settings first.");
    // exactly at the limit is accepted (and counts characters, not bytes)
    let (base, _rx) = mock(vec![(200, r#"{"choices":[{"message":{"content":"fine"}}]}"#.into())]);
    assert!(client(&base).rewrite(&"ä".repeat(8000), "fix", &cfg).is_ok());
}

#[test]
fn clean_output_matches_python_behaviour() {
    assert_eq!(clean_output("  hello  ", "x"), "hello");
    assert_eq!(clean_output("```\nhello\nworld\n```", "x"), "hello\nworld");
    assert_eq!(clean_output("```text\nhi\n```", "x"), "hi");
    assert_eq!(clean_output("```\ncode\n```", "```\nold\n```"), "```\ncode\n```", "keep fences if the original had them");
    assert_eq!(clean_output("\"hello\"", "x"), "hello");
    assert_eq!(clean_output("\u{201c}hello\u{201d}", "x"), "hello");
    assert_eq!(clean_output("'hi'", "x"), "hi");
    assert_eq!(clean_output("\"hello\"", "\"orig\" text"), "\"hello\"", "original started with a quote");
    assert_eq!(clean_output("\"a\" and \"b\"", "x"), "\"a\" and \"b\"", "inner quote of same kind -> leave");
    assert_eq!(clean_output("\"", "x"), "\"");
    assert_eq!(clean_output("\"hello\"", "\u{201c}orig\u{201d}"), "\"hello\"", "original was quoted in another style");
    assert_eq!(clean_output("<think>\nhmm\n</think>\n\nhello", "x"), "hello");
    assert_eq!(clean_output("``` \nno\n```", "x"), "``` \nno\n```", "space after fence is not a language tag");
}

#[test]
fn config_loading_is_forgiving() {
    use serde_json::json;
    let d = Config::default();
    assert_eq!(Config::from_value(&json!("garbage")), d);
    assert_eq!(Config::from_value(&json!([1, 2])), d);

    let c = Config::from_value(&json!({
        "provider": "nope", "min_chars": "40", "reminder_enabled": 0,
        "api_keys": {"openai": "sk-1", "evil": "x", "gemini": 5},
        "models": {"openai": "   ", "anthropic": "claude-custom"},
        "hotkey_show": "ctrl+alt+x", "unknown_key": true
    }));
    assert_eq!(c.provider, "gemini");
    assert_eq!(c.min_chars, 40);
    assert!(!c.reminder_enabled);
    assert_eq!(c.api_keys["openai"], "sk-1");
    assert_eq!(c.api_keys["gemini"], "", "non-string key ignored");
    assert!(!c.api_keys.contains_key("evil"));
    assert_eq!(c.models["openai"], "gpt-4o-mini", "blank model -> default");
    assert_eq!(c.models["anthropic"], "claude-custom");
    assert_eq!(c.hotkey_show, "ctrl+alt+x");

    assert_eq!(Config::from_value(&json!({"min_chars": 1})).min_chars, 3);
    assert_eq!(Config::from_value(&json!({"min_chars": 9999})).min_chars, 500);
    assert_eq!(Config::from_value(&json!({"min_chars": "abc"})).min_chars, 15);
    assert_eq!(Config::from_value(&json!({"min_chars": null})).min_chars, 15);
    assert!(!Config::default().has_key());
}

#[test]
fn config_round_trips_through_disk_in_the_python_file_format() {
    let dir = std::env::temp_dir().join(format!("airw-test-{}", std::process::id()));
    std::env::set_var("AIREWRITER_CONFIG_DIR", &dir);
    let mut c = Config::default();
    c.provider = "anthropic".into();
    c.api_keys.insert("anthropic".into(), "k".into());
    c.first_run_done = true;
    save_config(&c).unwrap();
    assert_eq!(load_config(), c);
    let text = std::fs::read_to_string(dir.join("config.json")).unwrap();
    assert!(text.contains("\n  \"provider\": \"anthropic\""), "2-space indented like json.dumps(indent=2)");
    // a config written by the Python version (with a BOM-less file and extra key) loads
    std::fs::write(dir.join("config.json"), r#"{"provider":"openai","api_keys":{"openai":"abc"},"min_chars":20}"#).unwrap();
    let py = load_config();
    assert_eq!((py.provider.as_str(), py.min_chars, py.has_key()), ("openai", 20, true));
    std::fs::write(dir.join("config.json"), "{ broken json").unwrap();
    assert_eq!(load_config(), Config::default());
    assert_eq!(std::fs::read_to_string(dir.join("config.broken.json")).unwrap(), "{ broken json", "a damaged file may hold API keys: keep it");
    log("hello log");
    assert!(std::fs::read_to_string(dir.join("log.txt")).unwrap().contains("hello log"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn local_model_needs_no_key_and_uses_the_configured_address() {
    let (base, rx) = mock(vec![(200, r#"{"choices":[{"message":{"content":"Fixed."},"finish_reason":"stop"}]}"#.into())]);
    let mut cfg = Config::default();
    cfg.provider = "local".into();
    cfg.local_url = format!("{base}/v1/");
    assert!(cfg.has_key(), "a local model is ready without a key");
    no_proxy_env();
    let out = Client::new().rewrite("fix me pls", "fix", &cfg).unwrap();
    assert_eq!(out, "Fixed.");
    let r = rx.recv().unwrap();
    assert_eq!(r.path, "/v1/chat/completions");
    assert_eq!(r.header("authorization"), None, "no key, no auth header");
    assert_eq!(r.body["model"], "llama3.2");
}

#[test]
fn local_server_down_gives_a_local_message() {
    no_proxy_env();
    let mut cfg = Config::default();
    cfg.provider = "local".into();
    cfg.local_url = "http://127.0.0.1:9/v1".into();
    let e = Client::new().rewrite("fix me pls", "fix", &cfg).unwrap_err();
    assert!(e.message.contains("local model server"), "{}", e.message);
}

#[test]
fn spaces_and_line_breaks_around_a_highlight_survive() {
    let (base, rx) = mock(vec![(200, r#"{"choices":[{"message":{"content":"Better"}}]}"#.into())]);
    let out = client(&base).rewrite("  bettr \r\n", "fix", &cfg_for("openai")).unwrap();
    assert_eq!(out, "  Better \r\n");
    assert_eq!(rx.recv().unwrap().body["messages"][1]["content"], "bettr");
}

#[test]
fn a_refusal_is_never_pasted() {
    for (provider, body) in [
        ("gemini", r#"{"candidates":[{"content":{"parts":[{"text":"I ca"}]},"finishReason":"SAFETY"}]}"#),
        ("openai", r#"{"choices":[{"message":{"content":"I ca"},"finish_reason":"content_filter"}]}"#),
        ("anthropic", r#"{"content":[{"type":"text","text":"I ca"}],"stop_reason":"refusal"}"#),
    ] {
        let (base, _rx) = mock(vec![(200, body.into())]);
        let e = client(&base).rewrite("some text", "rewrite", &cfg_for(provider)).unwrap_err();
        assert_eq!(e.message, "The AI declined to rewrite this text.", "{provider}");
    }
}

#[test]
fn local_address_may_omit_http_and_404_mentions_the_address() {
    let (base, _rx) = mock(vec![(200, r#"{"choices":[{"message":{"content":"ok"}}]}"#.into()), (404, "{}".into())]);
    let mut cfg = Config::default();
    cfg.provider = "local".into();
    cfg.local_url = format!("{}/v1", base.trim_start_matches("http://"));
    assert_eq!(client(&base).rewrite("some text", "fix", &cfg).unwrap(), "ok");
    assert!(client(&base).rewrite("some text", "fix", &cfg).unwrap_err().message.contains("address"));
}
