use std::{env, path::{Path, PathBuf}};

#[derive(Clone, Debug)]
pub struct Config {
    pub root: PathBuf,
    pub data_dir: PathBuf,
    pub output_dir: PathBuf,
    pub port: u16,
    /// 监听地址：默认仅本机 127.0.0.1；设为 0.0.0.0 等非回环地址进入局域网部署模式。
    pub host: String,
}

impl Config {
    pub fn from_env() -> crate::Result<Self> {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let data_dir = env::var_os("GDD_DATA_DIR").map(PathBuf::from).unwrap_or_else(|| root.join("data"));
        let output_dir = env::var_os("GDD_OUTPUT_DIR").map(PathBuf::from).unwrap_or_else(|| root.join("outputs"));
        let port = env::var("GDD_PORT").ok().map(|v| v.parse()).transpose().map_err(|_| crate::AppError::Invalid("GDD_PORT 必须是有效端口".into()))?.unwrap_or(8765);
        let host=env::var("GDD_HOST").unwrap_or_else(|_|"127.0.0.1".into());
        if host.parse::<std::net::IpAddr>().is_err() && host!="localhost" {
            return Err(crate::AppError::Invalid("GDD_HOST 必须是 IP 地址（如 0.0.0.0）或 localhost".into()));
        }
        Ok(Self { root, data_dir, output_dir, port, host })
    }

    pub fn with_dirs(root: impl AsRef<Path>, data: impl AsRef<Path>, outputs: impl AsRef<Path>, port: u16) -> Self {
        Self { root: root.as_ref().into(), data_dir: data.as_ref().into(), output_dir: outputs.as_ref().into(), port, host:"127.0.0.1".into() }
    }

    /// 局域网部署模式：监听地址不是回环地址。
    pub fn lan_mode(&self) -> bool { !(self.host=="127.0.0.1" || self.host=="localhost" || self.host=="::1") }

    pub fn init(&self) -> crate::Result<()> {
        std::fs::create_dir_all(&self.data_dir)?;
        std::fs::create_dir_all(&self.output_dir)?;
        Ok(())
    }

    pub fn database(&self) -> PathBuf { self.data_dir.join("gdd.db") }
}

/// 探测本机对局域网暴露的主用 IP（UDP connect 不发包，只取路由选路结果）。
pub fn lan_ip() -> Option<String> {
    let socket=std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    Some(socket.local_addr().ok()?.ip().to_string())
}

pub const MAX_MESSAGE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_TOOL_RESULT_BYTES: usize = 256 * 1024;
pub const MAX_SESSION_BYTES: usize = 6 * 1024 * 1024;
pub const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_IMAGE_DOWNLOAD: usize = 12 * 1024 * 1024;
pub const MAX_VISION_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_REVIEW_ROUNDS: u32 = 3;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lan_mode_detects_non_loopback_host() {
        let mut config=Config::with_dirs(".","data","outputs",8766);
        assert!(!config.lan_mode(),"默认回环地址是单机模式");
        config.host="0.0.0.0".into();
        assert!(config.lan_mode(),"0.0.0.0 是局域网部署模式");
        config.host="localhost".into();
        assert!(!config.lan_mode());
        config.host="::1".into();
        assert!(!config.lan_mode());
    }
    #[test]
    fn lan_ip_probe_returns_usable_address_or_none() {
        // CI/离线环境可能探测失败，两种结果都合法；只要不 panic 且非回环。
        if let Some(ip)=lan_ip() { assert!(!ip.starts_with("127.")); }
    }
}
