use std::net::SocketAddr;

use axum::http::Uri;
use form_urlencoded::byte_serialize;
use lapin::uri::{AMQPScheme, AMQPUri};
use sqlx::postgres::PgConnectOptions;

/// Not `Debug` on purpose: the connection options hold the DSN, which must never reach a log.
/// The same is true of the preview key, the GitHub key and the address of RabbitMQ.
pub struct Config {
    pub postgres: PgConnectOptions,
    pub addr: SocketAddr,
    pub preview_key: Option<String>,
    /// Origins whose pages may read the health and release endpoints.
    pub cors_origins: Vec<String>,
    /// The origin of this service as a browser sees it.
    pub public_origin: String,
    /// The landing page, where the mark in the header leads.
    pub landing_url: String,
    /// The landing page as this service reaches it, to see which release it shows (ADR 0016).
    pub web_url: Option<String>,
    /// The origin of `auth` as a browser sees it; also the issuer in its tokens.
    pub auth_url: String,
    pub auth_jwks_url: String,
    pub auth_grpc_url: String,
    /// Account events. Without it the life of a token is the limit.
    pub amqp_url: Option<AMQPUri>,
    /// Holds the folder `pkg` with the styles, the fonts and the WASM.
    pub site_dir: String,
    /// May write to the `web` repo. Without it releases are only stored.
    pub github_key: Option<String>,
    /// Another one than GitHub's only in tests.
    pub github_api_url: String,
    /// The author of the commits of the owner whose account names no GitHub address of its own.
    pub owner_github_email: Option<String>,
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
        let is_http = |uri: Uri| matches!(uri.scheme_str(), Some("http" | "https"));
        let landing_url = or("CMS_LANDING_URL", "http://localhost:4321/");
        if !landing_url.parse().is_ok_and(is_http) {
            return Err("CMS_LANDING_URL must be an address like http://localhost:4321/");
        }
        let web_url = value("CMS_WEB_URL");
        if !web_url.iter().all(|url| is_origin(url)) {
            return Err("CMS_WEB_URL must be an origin like http://web:4321");
        }
        let auth_url = or("CMS_AUTH_URL", "http://localhost:8083");
        if !is_origin(&auth_url) {
            return Err("CMS_AUTH_URL must be an origin like http://localhost:8083");
        }
        let jwks = format!("{auth_url}/.well-known/jwks.json");
        let auth_jwks_url = or("CMS_AUTH_JWKS_URL", &jwks);
        if !auth_jwks_url.parse().is_ok_and(is_http) {
            return Err(
                "CMS_AUTH_JWKS_URL must be an address like http://localhost:8083/.well-known/jwks.json",
            );
        }
        let auth_grpc_url = or("CMS_AUTH_GRPC_URL", "http://localhost:9083");
        if !is_origin(&auth_grpc_url) || !auth_grpc_url.starts_with("http://") {
            return Err("CMS_AUTH_GRPC_URL must be an address like http://localhost:9083");
        }
        let amqp_url = match value("CMS_AMQP_URL").map(|url| url.parse::<AMQPUri>()) {
            None => None,
            Some(Ok(mut url)) if url.scheme == AMQPScheme::AMQP => {
                // As the Go services read it: a slash at the end is the default virtual host, not one without a name.
                if url.vhost.is_empty() {
                    url.vhost = "/".into();
                }
                Some(url)
            }
            Some(_) => return Err("CMS_AMQP_URL must be an address like amqp://localhost:5672/"),
        };
        let preview_key = value("CMS_PREVIEW_KEY");
        // It opens all drafts, and nothing limits the tries.
        if preview_key.as_ref().is_some_and(|key| key.len() < 32) {
            return Err("CMS_PREVIEW_KEY must have at least 32 characters");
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
        let owner_github_email = value("CMS_OWNER_GITHUB_EMAIL");
        if !owner_github_email.iter().all(|email| is_noreply(email)) {
            return Err(
                "CMS_OWNER_GITHUB_EMAIL must be a GitHub noreply address like 12345+name@users.noreply.github.com",
            );
        }
        Ok(Self {
            postgres: dsn
                .parse()
                .map_err(|_| "CMS_POSTGRES_DSN is not a valid PostgreSQL URL")?,
            addr: or("CMS_ADDR", "0.0.0.0:8082")
                .parse()
                .map_err(|_| "CMS_ADDR must be an IP address and a port, like 0.0.0.0:8082")?,
            preview_key,
            cors_origins,
            public_origin,
            landing_url,
            web_url,
            auth_url,
            auth_jwks_url,
            auth_grpc_url,
            amqp_url,
            site_dir: or("CMS_SITE_DIR", "target/site"),
            github_key,
            github_api_url,
            owner_github_email,
        })
    }
}

impl Config {
    /// A page of `auth` that sends the browser back to `back`, a path of this service.
    pub fn at_auth(&self, page: &str, back: &str) -> String {
        let back = format!("{}{back}", self.public_origin);
        let back: String = byte_serialize(back.as_bytes()).collect();
        format!("{}{page}?return_to={back}", self.auth_url)
    }
}

/// `<id>+<login>@users.noreply.github.com` or `<login>@users.noreply.github.com`, in lower case: an address that names
/// nobody's mailbox and still gives a commit the GitHub account. The same rule as in `auth`.
pub fn is_noreply(email: &str) -> bool {
    let Some(name) = email.strip_suffix("@users.noreply.github.com") else {
        return false;
    };
    let login = match name.split_once('+') {
        Some((id, login))
            if (1..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()) =>
        {
            login
        }
        Some(_) => return false,
        None => name,
    };
    let letter = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    (1..=39).contains(&login.len())
        && login.bytes().all(letter)
        && !login.starts_with('-')
        && !login.ends_with('-')
        && !login.contains("--")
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
    fn noreply_addresses() {
        for email in [
            "12345+sample-p@users.noreply.github.com",
            "sample@users.noreply.github.com",
        ] {
            assert!(is_noreply(email), "{email}");
            let config = config(&[("CMS_OWNER_GITHUB_EMAIL", email)]).ok().unwrap();
            assert_eq!(config.owner_github_email.as_deref(), Some(email));
        }
        for email in [
            "",
            "a@b",
            "sample@users.noreply.github.com.example.org",
            "a+b+c@users.noreply.github.com",
        ] {
            assert!(!is_noreply(email), "{email}");
        }
    }

    #[test]
    fn unset_and_empty_values_have_defaults() {
        let empty = [
            ("CMS_ADDR", ""),
            ("CMS_PREVIEW_KEY", ""),
            ("CMS_CORS_ALLOWED_ORIGINS", ""),
            ("CMS_PUBLIC_ORIGIN", ""),
            ("CMS_LANDING_URL", ""),
            ("CMS_WEB_URL", ""),
            ("CMS_AUTH_URL", ""),
            ("CMS_AUTH_JWKS_URL", ""),
            ("CMS_AUTH_GRPC_URL", ""),
            ("CMS_AMQP_URL", ""),
            ("CMS_SITE_DIR", ""),
            ("CMS_GITHUB_KEY", ""),
            ("CMS_GITHUB_API_URL", ""),
            ("CMS_OWNER_GITHUB_EMAIL", ""),
        ];
        for variables in [&[][..], &empty] {
            let config = config(variables).ok().unwrap();
            assert_eq!(config.addr.to_string(), "0.0.0.0:8082");
            assert_eq!(config.preview_key, None);
            assert_eq!(config.cors_origins, ["http://localhost:4322"]);
            assert_eq!(config.public_origin, "http://localhost:8082");
            assert_eq!(config.landing_url, "http://localhost:4321/");
            assert_eq!(config.web_url, None);
            assert_eq!(config.auth_url, "http://localhost:8083");
            assert_eq!(
                config.auth_jwks_url,
                "http://localhost:8083/.well-known/jwks.json"
            );
            assert_eq!(config.auth_grpc_url, "http://localhost:9083");
            assert!(config.amqp_url.is_none());
            assert_eq!(config.site_dir, "target/site");
            assert_eq!(config.github_key, None);
            assert_eq!(config.github_api_url, "https://api.github.com");
            assert_eq!(config.owner_github_email, None);
        }
        assert_eq!(
            Config::new(|_| None).err(),
            Some("CMS_POSTGRES_DSN is not set")
        );
        let web = |url| config(&[("CMS_WEB_URL", url)]).map(|c| c.web_url);
        assert_eq!(
            web("http://web:4321").ok(),
            Some(Some("http://web:4321".into()))
        );
        assert!(web("http://web:4321/x").is_err());
    }

    #[test]
    fn addresses_at_auth_and_of_the_broker() {
        let read = |url| config(&[("CMS_AMQP_URL", url)]).ok().unwrap();
        for (url, vhost) in [
            ("amqp://mq:5672", "/"),
            ("amqp://mq:5672/", "/"),
            ("amqp://mq:5672/%2f", "/"),
            ("amqp://mq:5672/demo", "demo"),
        ] {
            assert_eq!(read(url).amqp_url.unwrap().vhost, vhost, "{url}");
        }
        assert_eq!(
            read("").at_auth("/sign-in", "/admin?a=1&b=é"),
            "http://localhost:8083/sign-in?return_to=http%3A%2F%2Flocalhost%3A8082%2Fadmin%3Fa%3D1%26b%3D%C3%A9"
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
        const { assert!(!Is::<crate::auth::User>::DEBUG) };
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
            (
                "CMS_LANDING_URL",
                &["/", "localhost:4321", "javascript:alert(1)", "ftp://a/"],
            ),
            (
                "CMS_AUTH_URL",
                &["localhost:8083", "http://localhost:8083/"],
            ),
            ("CMS_AUTH_JWKS_URL", &["/jwks.json", "file:///jwks.json"]),
            (
                "CMS_AUTH_GRPC_URL",
                &["localhost:9083", "https://auth.example.org"],
            ),
            (
                "CMS_AMQP_URL",
                &["localhost:5672", "http://localhost:5672/", "amqps://mq/"],
            ),
            ("CMS_PREVIEW_KEY", &["0123456789012345678901234567890"]),
            ("CMS_GITHUB_KEY", &["a b", "a\n", "é"]),
            (
                "CMS_OWNER_GITHUB_EMAIL",
                &[
                    "owner@example.org",
                    "owner@noreply.github.com",
                    "Owner@users.noreply.github.com",
                    "x1+owner@users.noreply.github.com",
                    "1+-owner@users.noreply.github.com",
                    "1+ow--ner@users.noreply.github.com",
                ],
            ),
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
