# Security policy

Attic holds your private conversations, so security reports get priority.

## Reporting a vulnerability

Please **do not open a public issue** for a security problem. Use GitHub's
[private vulnerability reporting](https://github.com/sksareen/attic/security/advisories/new)
instead. You should get a first reply within a few days.

Helpful details: the Attic version (`attic --version`), your OS, what you did, and
what happened.

## What counts

- Anything that sends vault data off your machine.
- A secret (API key, token, private key) that reaches `vault.db` or the search index
  unredacted.
- The sync daemon or MCP server accepting requests it should not (other origins,
  other hosts, missing pairing token).
- The browser extension reading pages other than the chat you have open.
- Problems in `install.sh` or release artifacts (checksums, downloads).

## Supported versions

Attic is pre-1.0. Fixes land on `main` and ship in the next release; please
upgrade to the latest release before reporting.
