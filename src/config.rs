use std::net::SocketAddr;

use axum::http::Uri;
use sqlx::postgres::PgConnectOptions;

/// Not `Debug` on purpose: the connection options hold the DSN, which must never reach a log.
/// The same is true of the preview key and the GitHub key.
pub struct Config {
    pub postgres: PgConnectOptions,
    pub addr: SocketAddr,
    pub preview_key: Option<String>,
    /// Origins whose pages may read the health and release endpoints.
    pub cors_origins: Vec<String>,
    /// The origin of this service as a browser sees it.
    pub public_origin: String,
    /// Holds the folder `pkg` with the styles, the fonts and the WASM.
    pub site_dir: String,
    /// May write to the `web` repo. Without it releases are only stored.
    pub github_key: Option<String>,
    /// Another one than GitHub's only in tests.
    pub github_api_url: String,
}

impl Config {
    /// Reads the `CMS_*` variables through `variable`; an empty value counts as unset.
    pub fn new(variable: impl Fn(&str) -> Option<String>) -> Result<Self, &'static str> {
        let value = |name| variable(name).filter(|v| !v.is_empty());
        let or = |name, default: &str| value(name).unwrap_or_else(|| default.into());

        let dsn = value("CMS_POSTGRES_DSN").ok_or("CMS_POSTGRES_DSN is not set")?;
        // SQLx accepts any URL scheme here, so a DSN of another database would pass.
        if !dsn.starts_with("postgres://") && !dsn.starts_with("postgresql://") {
            return Err("CMS_POSTGRES_DSN must start with postgres:// or postgresql://");
        }
        let cors_origins: Vec<_> = or("CMS_CORS_ALLOWED_ORIGINS", "http://localhost:4322")
            .split(',')
            .map(|origin| origin.trim().to_owned())
            .collect();
        if !cors_origins.iter().all(|origin| is_origin(origin)) {
            return Err(
                "CMS_CORS_ALLOWED_ORIGINS must be origins like http://localhost:4322, separated by commas",
            );
        }
        let public_origin = or("CMS_PUBLIC_ORIGIN", "http://localhost:8082");
        if !is_origin(&public_origin) {
            return Err("CMS_PUBLIC_ORIGIN must be an origin like http://localhost:8082");
        }
        let github_key = value("CMS_GITHUB_KEY");
        if !github_key
            .iter()
            .all(|key| key.bytes().all(|b| b.is_ascii_graphic()))
        {
            return Err("CMS_GITHUB_KEY must be ASCII text without spaces or line ends");
        }
        let github_api_url = or("CMS_GITHUB_API_URL", "https://api.github.com");
        if !is_origin(&github_api_url) {
            return Err("CMS_GITHUB_API_URL must be an origin like https://api.github.com");
        }
        Ok(Self {
            postgres: dsn
                .parse()
                .map_err(|_| "CMS_POSTGRES_DSN is not a valid PostgreSQL URL")?,
            addr: or("CMS_ADDR", "0.0.0.0:8082")
                .parse()
                .map_err(|_| "CMS_ADDR must be an IP address and a port, like 0.0.0.0:8082")?,
            preview_key: value("CMS_PREVIEW_KEY"),
            cors_origins,
            public_origin,
            site_dir: or("CMS_SITE_DIR", "target/site"),
            github_key,
            github_api_url,
        })
    }
}

/// Exactly as a browser writes it in `Origin`, because it is compared as text.
fn is_origin(text: &str) -> bool {
    let Ok(uri) = text.parse::<Uri>() else {
        return false;
    };
    let (Some(scheme), Some(host)) = (uri.scheme_str(), uri.host()) else {
        return false;
    };
    let port = match (scheme, uri.port_u16()) {
        ("http", Some(80)) | ("https", Some(443)) => return false,
        ("http" | "https", Some(port)) => format!(":{port}"),
        ("http" | "https", None) => String::new(),
        _ => return false,
    };
    let host_is_plain = host
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-.:[]".contains(&b));
    host_is_plain && text == format!("{scheme}://{host}{port}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const DSN: &str = "postgres://mrt3d@db.example:5433/content?sslmode=disable";

    /// The config of a valid DSN and the given variables.
    fn config(variables: &[(&str, &str)]) -> Result<Config, &'static str> {
        Config::new(|name| {
            let dsn = ("CMS_POSTGRES_DSN", DSN);
            let mut all = variables.iter().chain([&dsn]);
            all.find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        })
    }

    #[test]
    fn reads_dsn_and_addr() {
        let config = config(&[("CMS_ADDR", "127.0.0.1:9000")]).ok().unwrap();
        assert_eq!(config.postgres.get_host(), "db.example");
        assert_eq!(config.postgres.get_port(), 5433);
        assert_eq!(config.postgres.get_database(), Some("content"));
        assert_eq!(config.addr.to_string(), "127.0.0.1:9000");
    }

    #[test]
    fn unset_and_empty_values_have_defaults() {
        let empty = [
            ("CMS_ADDR", ""),
            ("CMS_PREVIEW_KEY", ""),
            ("CMS_CORS_ALLOWED_ORIGINS", ""),
            ("CMS_PUBLIC_ORIGIN", ""),
            ("CMS_SITE_DIR", ""),
            ("CMS_GITHUB_KEY", ""),
            ("CMS_GITHUB_API_URL", ""),
        ];
        for variables in [&[][..], &empty] {
            let config = config(variables).ok().unwrap();
            assert_eq!(config.addr.to_string(), "0.0.0.0:8082");
            assert_eq!(config.preview_key, None);
            assert_eq!(config.cors_origins, ["http://localhost:4322"]);
            assert_eq!(config.public_origin, "http://localhost:8082");
            assert_eq!(config.site_dir, "target/site");
            assert_eq!(config.github_key, None);
            assert_eq!(config.github_api_url, "https://api.github.com");
        }
        assert_eq!(
            Config::new(|_| None).err(),
            Some("CMS_POSTGRES_DSN is not set")
        );
    }

    /// `Debug` would put the keys and the DSN into a log one day.
    #[test]
    fn what_holds_a_key_is_not_debug() {
        trait Fallback {
            const DEBUG: bool = false;
        }
        impl<T> Fallback for T {}
        struct Is<T>(std::marker::PhantomData<T>);
        impl<T: std::fmt::Debug> Is<T> {
            const DEBUG: bool = true;
        }
        const { assert!(Is::<String>::DEBUG) };
        const { assert!(!Is::<Config>::DEBUG) };
        const { assert!(!Is::<crate::push::Pusher>::DEBUG) };
    }

    #[test]
    fn several_origins() {
        let origins = "http://localhost:4322, https://docs.example.org,http://[::1]:80801";
        assert!(config(&[("CMS_CORS_ALLOWED_ORIGINS", origins)]).is_err());
        let origins = "http://localhost:4322, https://docs.example.org,http://[::1]:8080";
        let config = config(&[("CMS_CORS_ALLOWED_ORIGINS", origins)])
            .ok()
            .unwrap();
        assert_eq!(
            config.cors_origins,
            [
                "http://localhost:4322",
                "https://docs.example.org",
                "http://[::1]:8080"
            ]
        );
    }

    #[test]
    fn rejects_invalid_values() {
        for (name, values) in [
            (
                "CMS_POSTGRES_DSN",
                &[
                    "",
                    "localhost:5432",
                    "mysql://mrt3d@localhost/mrt3d",
                    "postgres://mrt3d@localhost:port/mrt3d",
                    "postgres://mrt3d@localhost/mrt3d?sslmode=maybe",
                ][..],
            ),
            (
                "CMS_ADDR",
                &["8082", ":8082", "localhost:8082", "0.0.0.0:99999"],
            ),
            ("CMS_PUBLIC_ORIGIN", &["*", "http://localhost:8082/admin"]),
            ("CMS_GITHUB_KEY", &["a b", "a\n", "é"]),
            (
                "CMS_GITHUB_API_URL",
                &["api.github.com", "https://api.github.com/"],
            ),
            (
                "CMS_CORS_ALLOWED_ORIGINS",
                &[
                    "*",
                    "null",
                    "localhost:4322",
                    "http://localhost:4322/",
                    "http://localhost:4322,",
                    "http://localhost:4322,*",
                    "http://*.example.org",
                    "HTTP://localhost:4322",
                    "http://Localhost:4322",
                    "http://example.org:80",
                    "https://example.org:443",
                    "http://u@example.org",
                    "http://example.org?a",
                    "ftp://example.org",
                ],
            ),
        ] {
            for value in values {
                let error = config(&[(name, value)]).err();
                assert!(
                    error.is_some_and(|error| error.starts_with(name)),
                    "{value}: {error:?}"
                );
            }
        }
    }
}
