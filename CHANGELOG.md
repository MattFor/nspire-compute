# Changelog

## [Unreleased]

First release.

### Added

- `nspire-compute eval`: TI-Nspire CX CAS answers in the handheld's own forms, with angle mode, calculation mode,
  display digits and a time limit. Exit codes tell an error in the expression from a missing engine and a timeout.
- `nspire-compute mcp`: an MCP server with the tool `calculate`. It computes on the best free machine of a
  shared-compute mesh, and here when the mesh cannot take the calculation.
- An `nspire-compute` skill for Claude Code.
- `where: handheld` and `eval --handheld`: a real TI-Nspire types the expression into its Scratchpad and the answer
  comes back as an image of its screen. Off until the owner of the machine with the calculator turns it on. It
  refuses anything that could store a variable, loop, run a program or change a setting, before any key.
