use std::time::Duration;

use reqwest::{Client, Url, redirect};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep};
use xo_protocol::OidcTokenVerifier;

use crate::keys::{
    KeyError, OidcKeySet, OpenIdConfiguration, parse_discovery, parse_openid_configuration,
};

pub const MAX_RESPONSE_BYTES: usize = 256 * 1024;
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

const DISCOVERY_BASE_URL: &str = concat!(
    "https:/",
    "/client.discovery.minecraft-services.net/api/v1.0/discovery/MinecraftPE/builds"
);
const FALLBACK_SERVICE_URI: &str =
    concat!("https:/", "/authorization.franchise.minecraft-services.net");
const OPENID_CONFIGURATION_PATH: &str = "/.well-known/openid-configuration";
const FALLBACK_KEYS_PATH: &str = "/.well-known/keys";
const DEFAULT_REFRESH_INTERVAL: Duration = Duration::from_secs(60 * 60);
const DEFAULT_MIN_REFRESH_GAP: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Debug)]
pub struct RefresherConfig {
    pub discovery_url: String,
    pub fallback_service_uri: String,
    pub refresh_interval: Duration,
    pub min_refresh_gap: Duration,
    pub allow_loopback_http: bool,
}

impl RefresherConfig {
    #[must_use]
    pub fn mojang(game_version: &str) -> Self {
        Self {
            discovery_url: format!("{DISCOVERY_BASE_URL}/{game_version}"),
            fallback_service_uri: FALLBACK_SERVICE_URI.to_owned(),
            refresh_interval: DEFAULT_REFRESH_INTERVAL,
            min_refresh_gap: DEFAULT_MIN_REFRESH_GAP,
            allow_loopback_http: false,
        }
    }
}

#[derive(Clone)]
pub struct OidcKeys {
    issuer: String,
    keys: watch::Receiver<OidcKeySet>,
    refresh_requests: mpsc::Sender<()>,
}

impl OidcKeys {
    #[must_use]
    pub fn fixed(issuer: String, keys: OidcKeySet) -> Self {
        let (_, keys) = watch::channel(keys);
        let (refresh_requests, _) = mpsc::channel(1);
        Self {
            issuer,
            keys,
            refresh_requests,
        }
    }
}

impl OidcTokenVerifier for OidcKeys {
    fn issuer(&self) -> &str {
        &self.issuer
    }

    fn verify_rs256(&self, key_id: &str, signing_input: &[u8], signature: &[u8]) -> bool {
        let keys = self.keys.borrow();
        if !keys.contains(key_id) {
            let _ = self.refresh_requests.try_send(());
            return false;
        }
        keys.verify(key_id, signing_input, signature)
    }
}

pub async fn spawn_key_refresher(
    config: RefresherConfig,
) -> Result<(OidcKeys, JoinHandle<()>), KeyError> {
    let client = Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .redirect(redirect::Policy::none())
        .https_only(!config.allow_loopback_http)
        .build()
        .map_err(|_| KeyError::Request)?;
    let allow_http = config.allow_loopback_http;

    let service_uri = match fetch(&client, &config.discovery_url, allow_http).await {
        Ok(body) => parse_discovery(&body).unwrap_or(config.fallback_service_uri.clone()),
        Err(_) => config.fallback_service_uri.clone(),
    };
    let service_uri = service_uri.trim_end_matches('/').to_owned();
    let configuration_url = format!("{service_uri}{OPENID_CONFIGURATION_PATH}");
    let configuration = match fetch(&client, &configuration_url, allow_http).await {
        Ok(body) => parse_openid_configuration(&body).ok(),
        Err(_) => None,
    }
    .unwrap_or_else(|| OpenIdConfiguration {
        issuer: service_uri.clone(),
        jwks_uri: format!("{service_uri}{FALLBACK_KEYS_PATH}"),
    });

    let initial =
        OidcKeySet::from_jwks(&fetch(&client, &configuration.jwks_uri, allow_http).await?)?;
    let (publisher, keys) = watch::channel(initial);
    let (refresh_requests, requests) = mpsc::channel(1);
    let handle = tokio::spawn(refresh_loop(
        client,
        configuration.jwks_uri,
        allow_http,
        config.refresh_interval,
        config.min_refresh_gap,
        publisher,
        requests,
    ));

    Ok((
        OidcKeys {
            issuer: configuration.issuer,
            keys,
            refresh_requests,
        },
        handle,
    ))
}

async fn refresh_loop(
    client: Client,
    jwks_uri: String,
    allow_http: bool,
    interval: Duration,
    min_gap: Duration,
    publisher: watch::Sender<OidcKeySet>,
    mut requests: mpsc::Receiver<()>,
) {
    let mut last_refresh = Instant::now();
    loop {
        tokio::select! {
            () = sleep(interval) => {}
            request = requests.recv() => {
                if request.is_none() {
                    return;
                }
                if last_refresh.elapsed() < min_gap {
                    continue;
                }
            }
        }
        last_refresh = Instant::now();
        let refreshed = match fetch(&client, &jwks_uri, allow_http).await {
            Ok(body) => OidcKeySet::from_jwks(&body),
            Err(err) => Err(err),
        };
        if let Ok(keys) = refreshed {
            publisher.send_replace(keys);
        }
    }
}

async fn fetch(client: &Client, url: &str, allow_http: bool) -> Result<Vec<u8>, KeyError> {
    let parsed = Url::parse(url).map_err(|_| KeyError::InsecureUrl(url.to_owned()))?;
    let secure = parsed.scheme() == "https"
        || (allow_http
            && parsed.scheme() == "http"
            && matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")));
    if !secure {
        return Err(KeyError::InsecureUrl(url.to_owned()));
    }

    let mut response = client
        .get(parsed)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|_| KeyError::Request)?;
    if !response.status().is_success() {
        return Err(KeyError::Status(response.status().as_u16()));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| KeyError::Request)? {
        if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(KeyError::ResponseTooLarge {
                limit: MAX_RESPONSE_BYTES,
            });
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}
