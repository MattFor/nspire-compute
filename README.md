# Nspire Compute

[![CI](https://github.com/MattFor/nspire-compute/actions/workflows/ci.yml/badge.svg)](https://github.com/MattFor/nspire-compute/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

TI-Nspire CX CAS answers for AI agents and scripts: Nspire Desktop's engine on the best machine of a shared-compute mesh.

<!-- TODO before the first release: a terminal recording of `nspire-compute eval` and of a `calculate` call that ran on another machine, in docs/images/. -->

## Features

- Exact algebra, calculus, equation solving, matrices, statistics and finance, answered in the handheld's own forms:
  `solve(x^2=2,x)` gives `x=−√(2) or x=√(2)`.
- An MCP server with one tool, `calculate`, for AI agents.
- Expensive calculations go to the best free machine of a [shared-compute](https://github.com/MattFor/shared-compute)
  mesh, and run here when there is no mesh.
- Angle, exact or approximate, and display digits as on the handheld; a time limit on every calculation.
- Optional: a real TI-Nspire computes the answer in its Scratchpad, when the owner of the machine it is plugged into
  turns that on. The answer comes back as an image of the handheld's screen.
- An expression reaches the other machine as one argument. No shell reads it, and it never runs as Giac code.

TI-Nspire is a trademark of Texas Instruments. This project is not affiliated with or endorsed by TI.

## Requirements

Linux, Rust 1.92 or newer, and `giac` (Void: `xbps-install giac`; Ubuntu: `apt install xcas`).

## Install

```sh
git clone https://github.com/MattFor/nspire-desktop
git clone https://github.com/MattFor/nspire-driver
git clone https://github.com/MattFor/nspire-compute
cargo install --locked --path nspire-compute
```

## Usage

```sh
nspire-compute eval 'factor(x^4-1)'                       # (x-1)*(x+1)*(x^2+1)
nspire-compute eval --angle degree 'sin(30)'              # 1/2
nspire-compute eval --mode approx --digits fix3 'π^2/6'   # 1.645
claude mcp add nspire-compute -- nspire-compute mcp       # the calculate tool in Claude Code
```

Every option, exit code and MCP argument, the mesh capability and what differs from TI: [docs/usage.md](docs/usage.md).
The agent skill: [skills/nspire-compute](skills/nspire-compute/SKILL.md).

## Building

`cargo build --release`, then `cargo test`, with nspire-desktop and nspire-driver checked out next to this repo. The
symbolic tests say they were skipped when `giac` is missing. No test reaches a real calculator.

<!-- TODO(user): ## Disclosure, in your own words, if you choose to add one. -->

## License

MIT, see [LICENSE](LICENSE). By [MattFor](https://github.com/MattFor).
