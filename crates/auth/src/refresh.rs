use std::time::Duration;

use reqwest::{Client, Url, redirect};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep_until};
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
const DEFAULT_MIN_REFRESH_GAP: Duration = Duration::from_secs(30);
const DEFAULT_RETRY_DELAY: Duration = Duration::from_secs(60);

#[derive(Clone, Debug)]
pub struct RefresherConfig {
    pub discovery_url: String,
    pub fallback_service_uri: String,
    pub refresh_interval: Duration,
    pub min_refresh_gap: Duration,
    pub retry_delay: Duration,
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
            retry_delay: DEFAULT_RETRY_DELAY,
            allow_loopback_http: false,
        }
    }
}

#[derive(Debug)]
struct IssuerKeys {
    issuer: String,
    keys: OidcKeySet,
}

#[derive(Clone)]
pub struct OidcKeys {
    current: watch::Receiver<Option<IssuerKeys>>,
    refresh_requests: mpsc::Sender<()>,
}

impl OidcKeys {
    #[must_use]
    pub fn fixed(issuer: String, keys: OidcKeySet) -> Self {
        let (_, current) = watch::channel(Some(IssuerKeys { issuer, keys }));
        let (refresh_requests, _) = mpsc::channel(1);
        Self {
            current,
            refresh_requests,
        }
    }
}

impl OidcTokenVerifier for OidcKeys {
    fn trusts_issuer(&self, issuer: &str) -> bool {
        let current = self.current.borrow();
        current.as_ref().is_some_and(|known| known.issuer == issuer)
    }

    fn verify_rs256(&self, key_id: &str, signing_input: &[u8], signature: &[u8]) -> bool {
        let current = self.current.borrow();
        let known = current.as_ref().filter(|known| known.keys.contains(key_id));
        let Some(known) = known else {
            let _ = self.refresh_requests.try_send(());
            return false;
        };
        known.keys.verify(key_id, signing_input, signature)
    }
}

pub fn spawn_key_refresher(
    config: RefresherConfig,
) -> Result<(OidcKeys, JoinHandle<()>), KeyError> {
    let client = Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .redirect(redirect::Policy::none())
        .https_only(!config.allow_loopback_http)
        .build()
        .map_err(|_| KeyError::Request)?;
    let (publisher, current) = watch::channel(None);
    let (refresh_requests, requests) = mpsc::channel(1);
    let source = KeySource {
        client,
        config,
        configuration: None,
    };
    let refresher = tokio::spawn(refresh_loop(source, publisher, requests));
    let keys = OidcKeys {
        current,
        refresh_requests,
    };
    Ok((keys, refresher))
}

async fn refresh_loop(
    mut source: KeySource,
    publisher: watch::Sender<Option<IssuerKeys>>,
    mut requests: mpsc::Receiver<()>,
) {
    loop {
        let started = Instant::now();
        let (refresh_delay, request_delay) = match source.download().await {
            Ok(downloaded) => {
                if publisher.send_replace(Some(downloaded)).is_none() {
                    tracing::info!("Xbox login keys downloaded");
                }
                let config = &source.config;
                (config.refresh_interval, config.min_refresh_gap)
            }
            Err(err) => {
                let retry = source.config.retry_delay;
                if publisher.borrow().is_some() {
                    tracing::warn!(%err, ?retry, "Xbox login keys not refreshed, keeping the last ones");
                } else {
                    tracing::warn!(%err, ?retry, "no Xbox login keys yet, nobody can join");
                }
                (retry, retry)
            }
        };
        let mut next_refresh = started + refresh_delay;
        loop {
            tokio::select! {
                () = sleep_until(next_refresh) => break,
                request = requests.recv() => {
                    if request.is_none() {
                        return;
                    }
                    next_refresh = next_refresh.min(started + request_delay);
                }
            }
        }
    }
}

struct KeySource {
    client: Client,
    config: RefresherConfig,
    configuration: Option<OpenIdConfiguration>,
}

impl KeySource {
    async fn download(&mut self) -> Result<IssuerKeys, KeyError> {
        let configuration = match self.configuration.take() {
            Some(configuration) => configuration,
            None => match self.discover().await {
                Ok(configuration) => configuration,
                Err(guessed) => return self.keys_of(guessed).await,
            },
        };
        let downloaded = self.keys_of(configuration.clone()).await?;
        self.configuration = Some(configuration);
        Ok(downloaded)
    }

    async fn keys_of(&self, configuration: OpenIdConfiguration) -> Result<IssuerKeys, KeyError> {
        let keys = OidcKeySet::from_jwks(&self.fetch(&configuration.jwks_uri).await?)?;
        let issuer = configuration.issuer;
        Ok(IssuerKeys { issuer, keys })
    }

    async fn discover(&self) -> Result<OpenIdConfiguration, OpenIdConfiguration> {
        let discovered = self.fetch(&self.config.discovery_url).await;
        let service_uri = discovered
            .and_then(|body| parse_discovery(&body))
            .unwrap_or_else(|_| self.config.fallback_service_uri.clone());
        let service_uri = service_uri.trim_end_matches('/');
        let configuration = self
            .fetch(&format!("{service_uri}{OPENID_CONFIGURATION_PATH}"))
            .await;
        configuration
            .and_then(|body| parse_openid_configuration(&body))
            .map_err(|_| OpenIdConfiguration {
                issuer: format!("{service_uri}/"),
                jwks_uri: format!("{service_uri}{FALLBACK_KEYS_PATH}"),
            })
    }

    async fn fetch(&self, url: &str) -> Result<Vec<u8>, KeyError> {
        fetch(&self.client, url, self.config.allow_loopback_http).await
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
