use std::{net::SocketAddr, str::FromStr, sync::Arc};
use gdd_harness::{agent::runtime::AgentRuntime, config::Config, http::routes, repository::Repository, runner::Runner, secrets::SecretStore, workflow::Workflow};

#[tokio::main]
async fn main() -> gdd_harness::Result<()> {
    let config=Config::from_env()?;
    config.init()?;
    let lan=config.lan_mode();
    let mut lan_urls=Vec::new();
    if lan {
        if let Some(ip)=gdd_harness::config::lan_ip() { lan_urls.push(format!("http://{ip}:{}",config.port)); }
        else { lan_urls.push(format!("http://<本机局域网IP>:{}",config.port)); }
    }
    let repo=Repository::new(config.database())?;
    let secrets=SecretStore::new(&config.data_dir)?;
    let agents=Arc::new(AgentRuntime::new(repo.clone(),secrets.clone(),&config.root));
    let workflow=Workflow::new(repo.clone(),agents.clone(),config.clone());
    let runner=Runner::new(workflow.clone());
    let app=routes::app(repo,secrets,workflow,runner,agents,config.root.clone(),lan_urls);
    let address=SocketAddr::from_str(&format!("{}:{}",if config.host=="localhost"{"127.0.0.1".to_string()}else{config.host.clone()},config.port))
        .map_err(|_|gdd_harness::AppError::Invalid("监听地址无效".into()))?;
    let listener=tokio::net::TcpListener::bind(address).await?;
    println!("神的使者 工作台：http://127.0.0.1:{}",config.port);
    if lan {
        println!("\n局域网部署模式（GDD_HOST={}）：同一局域网内的其他机器可通过以下地址访问：",config.host);
        if let Some(ip)=gdd_harness::config::lan_ip() { println!("  http://{ip}:{}",config.port); }
        println!("  （如无法访问，请检查防火墙是否放行 TCP {} 端口）",config.port);
        println!("\n注意：当前不区分用户——局域网内任何机器都可以使用全部功能，包括创建/删除项目与消耗已配置的 API 额度。\n");
    }
    if std::env::var_os("GDD_NO_BROWSER").is_none() {
        let url=format!("http://127.0.0.1:{}",config.port);
        std::thread::spawn(move||{ let _=open::that(url); });
    }
    axum::serve(listener,app).await.map_err(|error|gdd_harness::AppError::Other(error.to_string()))
}
