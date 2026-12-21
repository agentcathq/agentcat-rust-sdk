//! The injected parameters must follow the tool's own parameters in the listed schema, and
//! customer schemas and results must keep their key order, so `serde_json/preserve_order` must be
//! on in the SDK's own dependency.
#[test]
fn serde_json_keeps_insertion_order() {
    let mut map = serde_json::Map::new();
    map.insert("query".into(), serde_json::json!({}));
    map.insert("session_id".into(), serde_json::json!("x"));
    map.insert("agent_id".into(), serde_json::json!(1));
    let text = serde_json::to_string(&map).unwrap();
    assert_eq!(text, r#"{"query":{},"session_id":"x","agent_id":1}"#);
}
