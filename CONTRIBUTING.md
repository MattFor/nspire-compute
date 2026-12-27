# Contributing

Bug reports, expression differences from TI's handheld and pull requests are welcome. The issue forms ask for what is
needed.

## Building

Rust 1.92 or newer, and `giac` on `PATH` for the symbolic tests (Void: `xbps-install giac`; Ubuntu: `apt install xcas`).
The engine crates come from [nspire-desktop](https://github.com/MattFor/nspire-desktop) and the handheld crates from
[nspire-driver](https://github.com/MattFor/nspire-driver) at pinned git tags. To build against local checkouts instead,
add `[patch."https://github.com/MattFor/nspire-desktop"]` or `[patch."https://github.com/MattFor/nspire-driver"]`
pointing at their `crates/` paths.

```sh
cargo build
cargo test
```

The symbolic tests say they were skipped when `giac` is missing. The handheld tests run against nspire-driver's
simulator and never reach a real calculator.

## Before a pull request

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
shellcheck packaging/licenses && shfmt -d -i 4 -ci -bn packaging/licenses
npx prettier@3.9.6 --check .
cargo deny --all-features --config deny.toml check
```

Commit messages: imperative, sentence case, no full stop, under 72 characters. Put formatting-only changes in their own
commit and user-visible changes under `## [Unreleased]` in `CHANGELOG.md`.

## Releasing

To rehearse a release, run `release.yml` by hand (Actions ▸ Release ▸ Run workflow): it builds every target and
publishes nothing.
