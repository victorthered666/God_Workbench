use std::{net::SocketAddr, str::FromStr, sync::Arc};
use gdd_harness::{agent::runtime::AgentRuntime, config::Config, http::routes, repository::Repository, runner::Runner, secrets::SecretStore, workflow::Workflow};

#[tokio::main]
async fn main() -> gdd_harness::Result<()> {
    let config=Config::from_env()?;
    config.init()?;
    let mut lan=config.lan_mode();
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
    // 部署开关是运行时可变的：路由侧 PUT /api/deployment 更新共享状态并 notify，
    // 主循环被唤醒后按新模式重新绑定监听地址（进行中的连接由已派生的任务继续服务）。
    let deployment=Arc::new(routes::DeploymentControl::new(lan_urls));
    let app=routes::app(repo,secrets,workflow,runner,agents,config.root.clone(),deployment.clone());
    if std::env::var_os("GDD_NO_BROWSER").is_none() {
        let url=format!("http://127.0.0.1:{}",config.port);
        std::thread::spawn(move||{ let _=open::that(url); });
    }
    loop {
        let host=if lan { "0.0.0.0" } else { "127.0.0.1" };
        let address=SocketAddr::from_str(&format!("{host}:{}",config.port))
            .map_err(|_|gdd_harness::AppError::Invalid("监听地址无效".into()))?;
        let listener=match tokio::net::TcpListener::bind(address).await {
            Ok(listener)=>listener,
            Err(error)=>return Err(gdd_harness::AppError::Other(format!("监听 {address} 失败：{error}"))),
        };
        println!("神的使者 工作台：http://127.0.0.1:{}{}",config.port,if lan{"（局域网模式）"}else{"（仅本机）"});
        if lan {
            if let Some(ip)=gdd_harness::config::lan_ip() { println!("  局域网访问：http://{ip}:{}",config.port); }
            println!("  注意：不区分用户——局域网内任何机器都可使用全部功能（含删除项目与消耗 API 额度）。");
        }
        let server=axum::serve(listener,app.clone());
        tokio::select! {
            result=server=>{ result.map_err(|error|gdd_harness::AppError::Other(error.to_string()))?; break; }
            _=deployment.rebind.notified()=>{
                // 等待 set_deployment 完成状态写入后读取目标模式；与当前一致则视为误触发。
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                if let Ok(next)=deployment.lan.read() { lan=*next; }
            }
        }
        println!("部署模式切换中……重新绑定监听地址");
    }
    Ok(())
}
