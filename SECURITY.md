# Security Policy

## Supported Versions

`xo` has no releases yet. Security fixes go to the `main` branch, so please check that the problem still exists there.

## Reporting a Vulnerability

Please do not open a public issue, pull request, or Discord message for a vulnerability.

Report it privately through [GitHub Security Advisories](https://github.com/iqox/xo/security/advisories/new). Include:

- what an attacker can do, and whether they need to be logged in
- the commit of `xo` and the operating system
- the steps, packet bytes, or code that reproduce it

You will be credited in the advisory unless you prefer otherwise.

## Scope

Anything a remote client can do that it should not is in scope. For example:

- crashing the server, or making it use excessive memory, processor time, or bandwidth
- joining as another player, or bypassing Xbox authentication
- duplicating items, or changing blocks and containers without permission
- reading data the server should not send, or exposing its private keys
- damaging a stored world, or misusing a crafted world file during import
