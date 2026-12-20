use std::sync::Arc;
use async_trait::async_trait;
use axum::{body::Body, http::{Request, StatusCode}};
use gdd_harness::{agent::runtime::{AgentExecutor, AgentRuntime, AgentTask}, config::Config, domain::{Annotation, Project, ProjectCreate, Role}, http::routes, repository::Repository, runner::Runner, secrets::SecretStore, workflow::Workflow};
use serde_json::{json, Value};
use tower::ServiceExt;

struct FakeAgents;
#[async_trait]
impl AgentExecutor for FakeAgents {
    async fn run(&self, _task: AgentTask, _project: &Project, _instruction: String, _feedback: &str) -> gdd_harness::Result<Value> { unreachable!() }
    async fn annotate(&self, _project: &Project, _path: &str, _title: &str) -> gdd_harness::Result<Vec<Annotation>> { Ok(vec![]) }
}

#[tokio::test]
async fn bootstrap_preview_and_export_gate_match_frontend_contract() {
    let dir=tempfile::tempdir().unwrap();
    let config=Config::with_dirs(env!("CARGO_MANIFEST_DIR"),dir.path(),dir.path().join("outputs"),8766);
    config.init().unwrap();
    let repo=Repository::new(config.database()).unwrap();
    let secrets=SecretStore::new(&config.data_dir).unwrap();
    let agents=Arc::new(AgentRuntime::new(repo.clone(),secrets.clone(),&config.root));
    let workflow=Workflow::new(repo.clone(),agents.clone(),config.clone());
    let project=workflow.create(&ProjectCreate{name:"测试".into(),purpose:"目的".into(),references:"参考".into(),platform:"".into(),audience:"".into()}).unwrap();
    repo.save_artifact(&project.id,"document",json!({"markdown":"# 测试\n\n| 操作 | 反馈 |\n| --- | --- |\n| 采集 | 入包 |"}),"").unwrap();
    let runner=Runner::new(workflow.clone());
    let app=routes::app(repo.clone(),secrets,workflow,runner,agents,config.root.clone(),std::sync::Arc::new(routes::DeploymentControl::new(vec![])));
    let response=app.clone().oneshot(Request::get("/api/bootstrap").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(response.status(),StatusCode::OK);
    let bytes=axum::body::to_bytes(response.into_body(),1_000_000).await.unwrap();
    let value:Value=serde_json::from_slice(&bytes).unwrap();
    assert!(value["roles"]["research"]["api_key_env"].is_string());
    assert!(value["roles"]["research"]["base_url"].is_string());
    let response=app.clone().oneshot(Request::get(format!("/api/projects/{}/preview",project.id)).body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(response.status(),StatusCode::OK);
    let bytes=axum::body::to_bytes(response.into_body(),1_000_000).await.unwrap();
    let value:Value=serde_json::from_slice(&bytes).unwrap();
    assert!(value["html"].as_str().unwrap().contains("<table>"),"preview should render Markdown tables");
    let response=app.clone().oneshot(Request::get(format!("/api/projects/{}/preview",project.id)).body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(response.status(),StatusCode::OK);
    let response=app.oneshot(Request::get(format!("/api/projects/{}/export",project.id)).body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(response.status(),StatusCode::CONFLICT);
}

#[tokio::test]
async fn deployment_switch_toggles_runtime_state_and_requires_token() {
    let dir=tempfile::tempdir().unwrap();
    let config=Config::with_dirs(env!("CARGO_MANIFEST_DIR"),dir.path(),dir.path().join("outputs"),8766);
    config.init().unwrap();
    let repo=Repository::new(config.database()).unwrap();
    let secrets=SecretStore::new(&config.data_dir).unwrap();
    let agents=Arc::new(AgentRuntime::new(repo.clone(),secrets.clone(),&config.root));
    let workflow=Workflow::new(repo.clone(),agents.clone(),config.clone());
    let runner=Runner::new(workflow.clone());
    let app=routes::app(repo,secrets,workflow,runner,agents,config.root.clone(),Arc::new(routes::DeploymentControl::new(vec![])));
    // 初始为本机模式
    let response=app.clone().oneshot(Request::get("/api/deployment").body(Body::empty()).unwrap()).await.unwrap();
    let value:Value=serde_json::from_slice(&axum::body::to_bytes(response.into_body(),1_000_000).await.unwrap()).unwrap();
    assert_eq!(value["lan"],serde_json::json!(false));
    // 无令牌的 PUT 被写保护拒绝
    let response=app.clone().oneshot(Request::put("/api/deployment").header("content-type","application/json").body(Body::from(r#"{"lan":true}"#)).unwrap()).await.unwrap();
    assert_eq!(response.status(),StatusCode::FORBIDDEN);
    // 取令牌后切换成功，共享状态更新
    let response=app.clone().oneshot(Request::get("/api/bootstrap").body(Body::empty()).unwrap()).await.unwrap();
    let boot:Value=serde_json::from_slice(&axum::body::to_bytes(response.into_body(),1_000_000).await.unwrap()).unwrap();
    let token=boot["csrf_token"].as_str().unwrap().to_string();
    let response=app.clone().oneshot(Request::put("/api/deployment")
        .header("x-gdd-token",&token).header("content-type","application/json").header("host","127.0.0.1:8766")
        .body(Body::from(r#"{"lan":true}"#)).unwrap()).await.unwrap();
    assert_eq!(response.status(),StatusCode::OK);
    let value:Value=serde_json::from_slice(&axum::body::to_bytes(response.into_body(),1_000_000).await.unwrap()).unwrap();
    assert_eq!(value["lan"],serde_json::json!(true));
    assert!(!value["lan_urls"].as_array().unwrap().is_empty(),"lan 模式应给出访问地址");
    // bootstrap 反映新状态
    let response=app.oneshot(Request::get("/api/bootstrap").body(Body::empty()).unwrap()).await.unwrap();
    let value:Value=serde_json::from_slice(&axum::body::to_bytes(response.into_body(),1_000_000).await.unwrap()).unwrap();
    assert_eq!(value["deployment_lan"],serde_json::json!(true));
    assert!(!value["lan_urls"].as_array().unwrap().is_empty());
}
