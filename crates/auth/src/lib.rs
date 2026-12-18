#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod keys;
mod refresh;

pub use keys::{
    KeyError, MAX_JWKS_KEYS, MIN_RSA_MODULUS_BITS, OidcKeySet, OpenIdConfiguration,
    parse_discovery, parse_openid_configuration,
};
pub use refresh::{
    MAX_RESPONSE_BYTES, OidcKeys, REQUEST_TIMEOUT, RefresherConfig, spawn_key_refresher,
};
