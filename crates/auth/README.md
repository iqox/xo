# xo-auth

OpenID signing keys for Minecraft: Bedrock Edition `1.26.70` login tokens.

## What this crate does

When a player signed in to Xbox Live joins, the client sends an RS256 token issued by the Minecraft authorization service. To trust that token, the server needs the service's current public keys. `xo-auth` discovers, downloads, caches, and refreshes those keys, and exposes them to `xo-protocol` through its `OidcTokenVerifier` trait.

- **Pure parsing (`parse_discovery`, `parse_openid_configuration`, `OidcKeySet`)**:
  - Reads the discovery document, the OpenID configuration, and the JWKS without any I/O.
  - Keeps only RSA signing keys of at least 2048 bits, rejects duplicate key ids, and accepts at most 32 keys.
  - Verifies RSASSA-PKCS1-v1_5 with SHA-256 signatures by key id.
- **Network refresh (`spawn_key_refresher`, `RefresherConfig`)**:
  - Follows discovery, then the OpenID configuration, then the JWKS. If discovery or the configuration fails, it falls back to the well-known authorization service address.
  - Accepts only HTTPS (plain HTTP only to loopback when explicitly allowed), follows no redirects, and bounds every request by a 10 second timeout and a 256 KiB body.
  - Never delays the start of the server. Until the first download succeeds no token is accepted, so nobody can join, and it is repeated every minute.
  - Refreshes hourly and when a token names an unknown key id, with a minimum gap between refreshes. A refresh that fails keeps the last keys, is logged, and is repeated after a minute, starting again from discovery.
- **Verifier handle (`OidcKeys`)**:
  - Cheap to clone and implements `OidcTokenVerifier`. A single background task owns the state and publishes new key sets through a `watch` channel, so no locks are shared.
  - `OidcKeys::fixed` builds a handle from a static key set, which is useful for tests and offline setups.
