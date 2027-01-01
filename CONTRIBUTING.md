# Contributing

## Local checks

Run the formatting, lint, and host-independent test gates before submitting:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked --no-default-features
```

The default `oracle` feature enables tests that invoke GNU Bash. Run the full
`cargo test --workspace --locked` suite only with the pinned GNU host described
below. The compatibility target and its source digest are recorded in
[`COMPATIBILITY.md`](COMPATIBILITY.md).

## GNU Readline oracle

The PTY oracle uses GNU Bash 5.3 linked to GNU Readline 8.3 patch level 6. The
patch-level variable declares the expected baseline; it does not prove which
library Bash loaded. Install the pinned Readline library with the checked-in
installer:

```sh
READLINE_ORACLE_VERSION=8.3 \
READLINE_ORACLE_PATCHLEVEL=6 \
READLINE_ORACLE_SHA256=fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc \
READLINE_ORACLE_CONFIGURE_FLAGS=--with-shared-termcap-library \
bash .github/scripts/install-readline-oracle.sh
```

The installer verifies the archive and all six official patch digests before
installing under `$HOME/.cache/sushline/readline-oracle`. For the matching Bash
5.3 host and its link to that library, follow the pinned steps in the
[`oracle` CI job](.github/workflows/ci.yml). Then run:

```sh
PATH="$HOME/.cache/sushline/bash-oracle/bin:$PATH" \
READLINE_ORACLE_PATCHLEVEL=6 \
cargo test --workspace --locked
```

Set `READLINE_ORACLE_PATCHLEVEL` only when Bash really loads the verified p6
library. Without that host, `cargo test --workspace --locked --no-default-features`
runs the remaining tests and skips Bash-hosted oracle targets.

## CI

Pull requests and supported branch pushes run the format/Clippy and
host-independent gates, the GNU oracle, and targeted Windows-terminal checks.
The workflow in [`.github/workflows/ci.yml`](.github/workflows/ci.yml) is the
source of truth for event routing and platform coverage. Locally run the
workflow guard's self-test with:

```sh
python3 .github/scripts/check-action-pins.py --self-test
```

The regular oracle job does not refresh upstream measurements. A manual
workflow dispatch with `refresh_upstream_measurements: true` runs the optional
[primary refresh](.github/scripts/run-oracle-primary-measurements.sh), an
independent replica measurement job, and agreement checks. The workflow records
both measurement bundles with provenance manifests; collection details are in
the [collector](.github/scripts/collect-oracle-measurements.py).
