# Changelog

## [Unreleased]

### Changed

- The experimental handheld mode stops before it types when the Scratchpad's entry line holds text or cannot be found.
- `calculate` says plainly that no machine on the mesh has `nspire-compute` when it computes here for that reason.

### Fixed

- The handheld mode types a fraction in brackets, so `1/2+3` is no longer computed as `string(1/2)+3`. This is not yet
  confirmed on a handheld.
- A home screen with Calculate selected no longer stops a handheld calculation. Neither does the mouse pointer when it
  stands away from the start of the entry line.

## [1.0.0] - 01:53 CET 20-12-2026

First release.

### Added

- `nspire-compute eval`: TI-Nspire CX CAS answers in the handheld's own forms, with angle mode, calculation mode,
  display digits, JSON output and a time limit. Exit codes separate expression errors, usage errors, missing engines
  and timeouts.
- `nspire-compute mcp`: an MCP server with one tool, `calculate`. It places calculations on the best free machine of a
  shared-compute mesh and falls back locally when no mesh machine is available.
- Static musl binaries for x86_64 and aarch64 Linux in GitHub releases, with `SHA256SUMS` and build provenance.
- An `nspire-compute` skill (`skills/nspire-compute/SKILL.md`) for MCP clients.
- Experimental `where: handheld` and `eval --handheld`: types a checked expression into a real TI-Nspire's Scratchpad
  and returns a screen image. Off by default and not yet tested on hardware; refuses expressions that could store a
  variable, loop, run a program or change a setting before pressing any key.

[1.0.0]: https://github.com/MattFor/nspire-compute/releases/tag/v1.0.0
