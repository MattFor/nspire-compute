# Changelog

## [Unreleased]

First release.

### Added

- `nspire-compute eval`: TI-Nspire CX CAS answers in the handheld's own forms, with angle mode, calculation mode,
  display digits and a time limit. Exit codes tell an error in the expression from a missing engine and a timeout.
- `nspire-compute mcp`: an MCP server with the tool `calculate`. It computes on the best free machine of a
  shared-compute mesh, and here when the mesh cannot take the calculation.
- An `nspire-compute` skill for Claude Code.
