# Usage

`nspire-compute` gives TI-Nspire CX CAS answers in the handheld's own forms. It runs the CAS layer of
[Nspire Desktop](https://github.com/MattFor/nspire-desktop): TI's syntax, commands and display rules in front of
[Giac](https://www-fourier.univ-grenoble-alpes.fr/~parisse/giac.html), which runs as a separate process. Numeric
entries and TI's own commands (finance, statistics, distributions, bases) need no Giac; symbolic ones do.

## Requirements

- Linux and `giac` on `PATH` (or `/usr/bin/giac`, or `NSPIRE_GIAC=/path/to/giac`). Void: `xbps-install giac`.
  Ubuntu: `apt install xcas`.
- For `where: auto`: [shared-compute](https://github.com/MattFor/shared-compute) on this machine, and on each machine
  that should take calculations, `nspire-compute`, `giac` and the capability below.

## Command line

```sh
nspire-compute eval 'solve(x^2=2,x)'                         # x=−√(2) or x=√(2)
nspire-compute eval --angle degree 'sin(30)'                 # 1/2
nspire-compute eval --mode approx --digits fix3 'π^2/6'      # 1.645
nspire-compute eval --json 'factor(x^4-1)'                   # {"exit":0,"answer":"(x-1)*(x+1)*(x^2+1)"}
nspire-compute eval -- -x^2+1                                # 1-x^2 (-- before an expression that starts with -)
```

`eval` evaluates here, always. Its words after the options are joined with spaces into one expression, a fresh
problem with no variables. Join statements with `:` (`f(x):=x^2:f(3)`).

| Option                            | Default  | What it changes                                                          |
|-----------------------------------|----------|--------------------------------------------------------------------------|
| `--angle radian\|degree\|gradian` | `radian` | Angle mode                                                               |
| `--mode auto\|exact\|approx`      | `auto`   | Calculation mode: `auto` is exact unless the input has a decimal         |
| `--digits float\|floatN\|fixN`    | `float6` | Display digits: N is 1 to 12 for Float, 0 to 12 for Fix                  |
| `--timeout SECS`                  | `30`     | Time limit, 1 to 600 s                                                   |
| `--json`                          | off      | One JSON object on stdout: `exit`, `answer`, `full`, `cut_from`, `error` |
| `--handheld`                      | off      | Evaluate on the TI-Nspire connected here: not available yet (below)      |

The other document settings are TI's defaults: Real, Normal exponent format, Rectangular vectors, Decimal base, SI
units, CAS on.

| Exit code | Meaning                                                                     |
|-----------|-----------------------------------------------------------------------------|
| 0         | The answer is on stdout                                                     |
| 1         | The expression has an error: TI's message (`Error: Syntax error`) on stderr |
| 2         | The command line is wrong                                                   |
| 3         | No engine: `giac` is missing or failed (with `--handheld`: no calculator)   |
| 4         | The time limit ran out                                                      |

`full` holds the answer with 14 significant digits, when that differs from the display. The answer uses Unicode
for TI's symbols: `−` (U+2212) for negation, `√`, `π`, `ℯ`, `𝒊`, `ᴇ` for the exponent, `∞`.

## MCP server

`nspire-compute mcp` speaks MCP over stdin and stdout. In Claude Code, with the
[skill](../skills/nspire-compute/SKILL.md):

```sh
claude mcp add nspire-compute -- nspire-compute mcp
mkdir -p ~/.claude/skills && cp -r skills/nspire-compute ~/.claude/skills/
```

Other clients:

```json
{
  "mcpServers": {
    "nspire-compute": { "command": "nspire-compute", "args": ["mcp"] }
  }
}
```

It has one tool, `calculate`:

| Argument     | Default  | Meaning                                                       |
|--------------|----------|---------------------------------------------------------------|
| `expression` | required | TI syntax, at most 4096 bytes                                 |
| `angle`      | `radian` | As `--angle`                                                  |
| `mode`       | `auto`   | As `--mode`                                                   |
| `digits`     | `float6` | As `--digits`                                                 |
| `timeout`    | `30`     | 1 to 45 s, so that a call ends before a client's 60 s timeout |
| `where`      | `auto`   | `auto` (the mesh, else here), `here` or `handheld` (below)    |

The result has `answer`, `full` and `cut_from` as above, `machine` (the mesh node that computed it, or `here`) and
`note` (why `auto` computed it here). An error in the expression is a tool error with TI's message and the machine.

## On a shared-compute mesh

With `where: auto` the server asks the mesh for the best free machine that announces `tool/nspire-compute`
(`shared-compute where --json tool/nspire-compute`). It runs `nspire-compute eval` there as a job:

```sh
shared-compute run --on NODE --no-inputs --no-return --timeout LIMIT+5 -- nspire-compute eval --json … -- EXPR
```

The job sends no files and brings none back. The expression is one word after `--`, and the job has several words,
so shared-compute runs it without a shell: quotes, `;`, `$()` and newlines in an expression stay text. The server
computes here instead, and says why in `note`, when `shared-compute` is missing, no machine can take the job, or the
job fails on the way. An error in the expression or a timeout on the other machine is the result; it is not
computed again here. A job that gives no answer in its limit plus 10 s ends the call with an error, and nothing is
computed here. A cancelled call stops the `shared-compute run` here; the job on the other machine stops at its own
limit.

Each machine that should take calculations declares the capability in its shared-compute `config.toml`, then runs
`shared-compute daemon --reload`:

```toml
[[capability]]
id = "tool/nspire-compute"
description = "nspire-compute with Giac: TI-Nspire CX CAS answers"
probe = "nspire-compute eval 'factor(x^2-1)' >/dev/null 2>&1"
```

The probe runs one symbolic entry, so a machine with a missing or broken `giac` does not announce the capability.

## The handheld

`where: handheld` sends the calculation to the machine that announces a TI-Nspire (`device/nspire`); without
shared-compute, to this machine. It never falls back to the engine. There, `nspire-compute eval --handheld` looks
for a calculator on USB, by its IDs in `/sys/bus/usb/devices`, without a word to the calculator. Evaluating on
the handheld itself is not built yet: the call says whether that machine has a calculator, then refuses with exit
code 3.

The capability, in the `config.toml` of each machine a calculator may be plugged into:

```toml
[[capability]]
id = "device/nspire"
description = "TI-Nspire calculator on USB"
probe = 'for d in /sys/bus/usb/devices/*/; do [ "$(cat "$d/idVendor" 2>/dev/null)" = 0451 ] || continue; case "$(cat "$d/idProduct")" in e0[1-3][0-9a-f]) exit 0 ;; esac; done; exit 1'
```

The probe reads only the USB IDs that Linux lists; shared-compute runs it again every five minutes.

## Limits

- Expression: 4096 bytes. Answer: 24 000 bytes; a longer one is cut on a character, and `cut_from` gives its length.
- Time: Giac is stopped at the limit; `eval` ends at most two seconds later, whatever runs.
- Each call starts Giac anew (about a quarter of a second) when it needs it. A mesh job adds the time to place and
  start it.
- Expressions cannot run Giac code of their own: the CAS layer translates TI text and never passes it through. As a
  second guard, the MCP server starts each calculation in the temporary folder, and a mesh job runs in an empty one.

## What differs from TI

The CAS layer matches TI's own answers in about 89 % of the reference guide's examples, and gives the right value in
another 7 %. Where it differs, it is in form, mostly: see
[nspire-cas](https://github.com/MattFor/nspire-desktop/tree/master/crates/nspire-cas#fidelity) for the list. Known
gaps:

- `deSolve` answers only what Giac solves explicitly; TI also gives implicit solutions.
- Nonlinear systems without a starting guess, and numeric factoring in Auto mode, can give fewer answers than TI.
- Each call is a new problem: nothing carries over between calls, as if each had its own document.
- No Complex format option: the format is Real. Complex input (`@i`) and `cSolve`, `cZeros` give complex answers.
