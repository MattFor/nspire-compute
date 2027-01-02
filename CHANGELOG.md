# Changelog

## [1.1.0] - 18:04 CET 02-01-2027

### Added

- Each release archive holds the licences of the Rust crates in the program.

### Changed

- The answers come from the engine of Nspire Desktop 1.1.0.
- `nInt` and `nSolve` answer without Giac, so they also work where Giac is not installed.
- Entries that store many values are much faster: 300 stores in one entry took 1 s and now take 0.01 s.

### Fixed

- `solve` finds more solutions: `solve(abs(sin(x))=1,x)` and `solve(0.5*x^2-1.5*x=1,x)` were `false`, and
  `solve(x^3-x-3=0,x)` was an error.
- Inequalities with letters list their cases: `solve(a*x≤b,x)` was `x=b/a`, and `solve(x^2<a,x)` was `false`.
- `∫(1/x,x,−1,1)` is `undef`; it was 0.
- `nInt` of a fast oscillation gives one right number: `nInt(sin(1000*x),x,0,100)` gave a list of two.
- `fMin` and `fMax` find the lowest and highest point of a range: `fMin(cos(x)+sin(x),x,0,2*π)` was at its ends.
- A number is added to each element of a list that a function gives: `seq(y^i,i,1,3)+5` is `{y+5,y^2+5,y^3+5}`.
- `0.1+0.2=0.3` is `true`; it was `false`. `ℯ^(1000.)` is `1.97007ᴇ434`; it was 0.
- `36*_km/_hr▶_m/_s` and `[[5,4][4,5]]^(1/2)` have an answer; they were errors.
- A function with too many arguments gives an error: `sin(1,2)` was `sin(1)`.

## [1.0.1] - 21:21 CET 27-12-2026

### Added

- Official MCP Registry bundle (`.mcpb`) and manifest (`io.github.MattFor/nspire-compute`).

### Changed

- The experimental handheld mode stops before it types when the Scratchpad's entry line holds text or cannot be found.
- `calculate` says plainly that no machine on the mesh has `nspire-compute` when it computes here for that reason.

### Fixed

- The experimental handheld mode computes expressions with fractions. Before, it typed `1/2+3` as `string(1/2)+3`, which
  gave a wrong answer.
- A sum of thousands of terms, such as `Σ(sin(k),k,1,3900)`, no longer ends the program.
- A full Scratchpad, a home screen with Calculate selected or the mouse pointer beside the entry line no longer stops a
  handheld calculation.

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

[1.1.0]: https://github.com/MattFor/nspire-compute/releases/tag/v1.1.0
[1.0.1]: https://github.com/MattFor/nspire-compute/releases/tag/v1.0.1
[1.0.0]: https://github.com/MattFor/nspire-compute/releases/tag/v1.0.0
