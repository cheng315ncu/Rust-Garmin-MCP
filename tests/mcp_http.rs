use std::time::Duration;

use garmin_mcp::{client::GarminApiClient, di_auth::DiSession, tools::GarminMcpServer};
use rmcp::transport::streamable_http_server::{
    session::local::LocalSessionManager, StreamableHttpService,
};
use serde_json::{json, Value};

#[tokio::test]
async fn older_mcp_client_can_initialize_and_list_tool_schemas() {
    let http = rquest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let session = DiSession {
        access_token: "test".into(),
        refresh_token: "test".into(),
        expires_at: u64::MAX,
        refresh_expires_at: u64::MAX,
        client_id: "test".into(),
        account: None,
    };
    let server = GarminMcpServer::new(GarminApiClient::new(http.clone(), session, "test".into()));
    let service = StreamableHttpService::new(
        move || Ok(server.clone()),
        LocalSessionManager::default().into(),
        Default::default(),
    );
    let router = axum::Router::new().nest_service("/mcp", service);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let server_task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

    let request = || {
        http.post(&url)
            .header("Accept", "application/json, text/event-stream")
    };
    let protocol_version = "2025-03-26";
    let initialized = request()
        .json(&json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": protocol_version, "capabilities": {},
                        "clientInfo": { "name": "test", "version": "1" } }
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let session_id = initialized.headers()["mcp-session-id"].clone();
    let response_json = |body: String| -> Value {
        let json = body
            .lines()
            .filter_map(|line| line.strip_prefix("data:").map(str::trim))
            .find(|line| !line.is_empty())
            .unwrap_or(&body);
        serde_json::from_str(json).unwrap_or_else(|err| panic!("{err}: {body:?}"))
    };
    let handshake = response_json(initialized.text().await.unwrap());
    assert_eq!(handshake["result"]["protocolVersion"], protocol_version);

    let session_request = || {
        request()
            .header("MCP-Session-Id", session_id.clone())
            .header("MCP-Protocol-Version", protocol_version)
    };
    let notification = session_request()
        .json(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
        .send()
        .await
        .unwrap();
    assert_eq!(notification.status().as_u16(), 202);
    let list = session_request()
        .json(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let list = response_json(list.text().await.unwrap());
    let tools = list["result"]["tools"].as_array().unwrap();
    let sleep_range = tools
        .iter()
        .find(|tool| tool["name"] == "get_sleep_range")
        .unwrap();
    let schema = &sleep_range["inputSchema"];
    assert_eq!(schema["type"], "object");
    assert_eq!(schema["required"], json!(["start_date", "end_date"]));
    assert!(schema["properties"]["format"].is_object());

    server_task.abort();
}
