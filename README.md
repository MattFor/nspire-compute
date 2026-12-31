# Nspire Compute

[![CI](https://github.com/MattFor/nspire-compute/actions/workflows/ci.yml/badge.svg)](https://github.com/MattFor/nspire-compute/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/MattFor/nspire-compute)](https://github.com/MattFor/nspire-compute/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![MCP Registry](https://img.shields.io/badge/MCP%20Registry-nspire--compute-blue)](https://registry.modelcontextprotocol.io/?q=io.github.MattFor/nspire-compute)
![|](https://img.shields.io/badge/-6e7681?style=flat)
[![Discord](https://img.shields.io/badge/Discord-5865F2?logo=discord&logoColor=white)](https://discord.gg/T2yNra8A9x)
[![Ko-fi](https://img.shields.io/badge/Ko--fi-FF5E5B?logo=kofi&logoColor=white)](https://ko-fi.com/mattfor)

TI-Nspire CX CAS answers for AI agents and scripts: Nspire Desktop's engine on the best machine of a shared-compute mesh.

![Four terminals with nspire-compute eval: equations, calculus, matrices with statistics and finance, and the JSON output next to the MCP tool](docs/images/showcase.png)

## Features

- Exact algebra, calculus, equation solving, matrices, statistics and finance in TI-Nspire forms:
  `solve(x^2=2,x)` gives `x=−√(2) or x=√(2)`.
- An MCP server (`nspire-compute mcp`) with one tool, `calculate`, for AI agents.
- Mesh placement through [shared-compute](https://github.com/MattFor/shared-compute): calculations go to the best free
  machine, and run locally when no mesh is available.
- Angle mode, calculation mode, display digits and a time limit on every call. Each expression passes as one argument,
  never through a shell or as Giac code.
- Handheld mode (`eval --handheld` and `where: handheld`) types a checked expression into a real TI-Nspire's Scratchpad
  and returns a screen image. It is experimental and off by default. On hardware only `1+1`, `x^2+1` and `1/2+3` are
  tested, with a slower build that takes a screenshot after every key.

TI-Nspire is a trademark of [Texas Instruments](https://education.ti.com). This project is not affiliated with or endorsed by TI.

## Requirements

Linux and `giac` at runtime (`xbps-install giac` on Void; `apt install xcas` on Debian and Ubuntu). Giac runs as a
separate process and is never linked. Building from source needs Rust 1.92 or newer. Mesh placement needs
[shared-compute](https://github.com/MattFor/shared-compute).

## Install

Download the static x86_64 or aarch64 Linux archive from [Releases](https://github.com/MattFor/nspire-compute/releases):

```sh
tar -xzf nspire-compute-x86_64-unknown-linux-musl-v*.tgz
install -Dm755 nspire-compute-x86_64-unknown-linux-musl-v*/nspire-compute ~/.local/bin/nspire-compute
```

Or build from source:

```sh
git clone https://github.com/MattFor/nspire-compute
cargo install --locked --path nspire-compute
```

MCP Registry name: `mcp-name: io.github.MattFor/nspire-compute`

## Usage

```sh
nspire-compute eval 'solve(x^2=2,x)'                      # x=−√(2) or x=√(2)
nspire-compute eval 'factor(x^4-1)'                       # (x-1)*(x+1)*(x^2+1)
nspire-compute eval --angle degree 'sin(30)'              # 1/2
nspire-compute eval --mode approx --digits fix3 'π^2/6'   # 1.645
nspire-compute eval --json 'factor(x^4-1)'                # JSON reply with exit code
claude mcp add nspire-compute -- nspire-compute mcp       # add to Claude Code
```

Other MCP clients:

```json
{
  "mcpServers": {
    "nspire-compute": { "command": "nspire-compute", "args": ["mcp"] }
  }
}
```

### Shared-compute mesh

With `where: auto` (the default), `calculate` asks `shared-compute` for the best free machine announcing
`tool/nspire-compute`, and computes locally when none is available.

Every option, exit code, mesh capability config, handheld safety rule and difference from TI:
[docs/usage.md](docs/usage.md). The agent skill: [skills/nspire-compute](skills/nspire-compute/SKILL.md).

## Building

`cargo build --release --locked`, then `cargo test --locked`. The symbolic tests say they were skipped when `giac` is
missing. Handheld tests run against nspire-driver's simulator and never contact a real calculator.

## Contributing

Issues and pull requests are welcome; see [CONTRIBUTING.md](CONTRIBUTING.md).

## License

MIT, see [LICENSE](LICENSE). By [MattFor](https://github.com/MattFor).
