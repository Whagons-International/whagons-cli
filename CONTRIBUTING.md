# Contributing

The CLI and MCP server live in this repository and ship as one `whagons`
package. Keep MCP tools as adapters over the CLI commands so both interfaces
share login, API requests, permission checks, attribution and errors.

## Local development

Install stable Rust, at least the `rust-version` in `Cargo.toml`, then run:

```sh
cargo test --locked --all-targets
cargo run --locked -- --help
```

`AGENTS.md` lists the checks for the remote MCP worker, npm launcher and
install scripts.

Tests use a local fake gateway and need no Whagons credentials or access to
private repositories. For an optional live test, use your own test account
and organization, following `AGENTS.md`. Never commit credentials, saved
profiles, browser recordings or live customer responses.

Use the versioned Whagons External API, not generated application bindings
or direct Gonvex SDK calls. Add API operations to the consumer contract and
preserve existing command names, flags and JSON output.

## Pull requests

Explain the user-visible behavior and the checks you ran. Add fake-gateway
coverage for command behavior changes. Report vulnerabilities privately as
explained in `SECURITY.md`.

## Distribution

`node scripts/release.mjs <version> --from-dir <dir>` packages prebuilt
binaries into the six platform packages, the shared npm launcher, and GitHub
archives locally. Every package and archive
must include `LICENSE`. Publishing is a separate maintainer action.
