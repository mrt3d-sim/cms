use std::net::SocketAddr;

use sqlx::postgres::PgConnectOptions;

/// Not `Debug` on purpose: the connection options hold the DSN, which must never reach a log.
/// The same is true of the preview key.
pub struct Config {
    pub postgres: PgConnectOptions,
    pub addr: SocketAddr,
    pub preview_key: Option<String>,
}

impl Config {
    /// Takes the values of `CMS_POSTGRES_DSN`, `CMS_ADDR` and `CMS_PREVIEW_KEY`; an empty value counts as unset.
    pub fn new(
        dsn: Option<String>,
        addr: Option<String>,
        preview_key: Option<String>,
    ) -> Result<Self, &'static str> {
        let dsn = dsn
            .filter(|v| !v.is_empty())
            .ok_or("CMS_POSTGRES_DSN is not set")?;
        // SQLx accepts any URL scheme here, so a DSN of another database would pass.
        if !dsn.starts_with("postgres://") && !dsn.starts_with("postgresql://") {
            return Err("CMS_POSTGRES_DSN must start with postgres:// or postgresql://");
        }
        Ok(Self {
            postgres: dsn
                .parse()
                .map_err(|_| "CMS_POSTGRES_DSN is not a valid PostgreSQL URL")?,
            addr: addr
                .filter(|v| !v.is_empty())
                .as_deref()
                .unwrap_or("0.0.0.0:8082")
                .parse()
                .map_err(|_| "CMS_ADDR must be an IP address and a port, like 0.0.0.0:8082")?,
            preview_key: preview_key.filter(|v| !v.is_empty()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DSN: &str = "postgres://mrt3d@db.example:5433/content?sslmode=disable";

    fn config(dsn: &str, addr: &str) -> Result<Config, &'static str> {
        Config::new(Some(dsn.into()), Some(addr.into()), None)
    }

    #[test]
    fn reads_dsn_and_addr() {
        let config = config(DSN, "127.0.0.1:9000").ok().unwrap();
        assert_eq!(config.postgres.get_host(), "db.example");
        assert_eq!(config.postgres.get_port(), 5433);
        assert_eq!(config.postgres.get_database(), Some("content"));
        assert_eq!(config.addr.to_string(), "127.0.0.1:9000");
    }

    #[test]
    fn addr_defaults_to_port_8082() {
        for addr in [None, Some(String::new())] {
            let config = Config::new(Some(DSN.into()), addr, None).ok().unwrap();
            assert_eq!(config.addr.to_string(), "0.0.0.0:8082");
        }
    }

    #[test]
    fn an_empty_preview_key_is_no_key() {
        for (value, key) in [(None, None), (Some(""), None), (Some("k"), Some("k"))] {
            let config = Config::new(Some(DSN.into()), None, value.map(Into::into));
            assert_eq!(config.ok().unwrap().preview_key.as_deref(), key);
        }
    }

    #[test]
    fn rejects_missing_and_invalid_values() {
        for dsn in [None, Some(String::new())] {
            assert_eq!(
                Config::new(dsn, None, None).err(),
                Some("CMS_POSTGRES_DSN is not set")
            );
        }
        for dsn in [
            "localhost:5432",
            "mysql://mrt3d@localhost/mrt3d",
            "postgres://mrt3d@localhost:port/mrt3d",
            "postgres://mrt3d@localhost/mrt3d?sslmode=maybe",
        ] {
            let error = config(dsn, "").err().unwrap();
            assert!(error.starts_with("CMS_POSTGRES_DSN"), "{dsn}: {error}");
        }
        for addr in ["8082", ":8082", "localhost:8082", "0.0.0.0:99999"] {
            let error = config(DSN, addr).err().unwrap();
            assert!(error.starts_with("CMS_ADDR"), "{addr}: {error}");
        }
    }
}
