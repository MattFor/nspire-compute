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
| `--handheld`                      | off      | Evaluate on the TI-Nspire connected here, if its owner turned that on    |

The other document settings are TI's defaults: Real, Normal exponent format, Rectangular vectors, Decimal base, SI
units, CAS on.

| Exit code | Meaning                                                                     |
|-----------|-----------------------------------------------------------------------------|
| 0         | The answer is on stdout                                                     |
| 1         | The expression has an error: TI's message (`Error: Syntax error`) on stderr |
| 2         | The command line is wrong                                                   |
| 3         | No engine: `giac` is missing or failed (with `--handheld`: see below)       |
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
`note` (why `auto` computed it here). From the handheld, the answer is an image and there is no `answer` text. An error in the expression is a tool error with TI's message and the machine.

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

Each machine that should take calculations declares the capability in its shared-compute `config.toml`. A new
capability needs `shared-compute daemon --restart`, which stops the jobs that run there (`--reload` does not add it):

```toml
[[capability]]
id = "tool/nspire-compute"
description = "nspire-compute with Giac: TI-Nspire CX CAS answers"
probe = "nspire-compute eval 'factor(x^2-1)' >/dev/null 2>&1"
```

The probe runs one symbolic entry, so a machine with a missing or broken `giac` does not announce the capability.

## The handheld

This path is experimental and off by default. On hardware only `1+1`, `x^2+1` and `1/2+3` are tested, on a TI-Nspire
CX II-T CAS with OS 6.4, with a screenshot after every key. Up to 20 keys between two screenshots, as below, are not.

`where: handheld` sends the calculation to the machine that announces a TI-Nspire (`device/nspire`); without
shared-compute, to this machine. It never falls back to the engine. There, `nspire-compute eval --handheld` types the
expression into the calculator's Scratchpad and returns a picture of the answer. Use it for TI's own answer, not for
speed: the engine is faster.

### Off by default twice

1. The owner of the machine with the calculator turns it on: the line `handheld = true` in
   `~/.config/nspire-compute/config.toml` (or `$XDG_CONFIG_HOME/nspire-compute/config.toml`). It is a config file
   key, not an environment variable, because shared-compute starts a job with only `HOME`, `LANG`, `TERM` and `PATH`.
   Without the line, the call refuses with exit code 3 and names the line and the file.
2. The caller asks for it: `where: handheld`, or `eval --handheld`.

### Refused before any key

These checks need no calculator. A refusal sends no key and has exit code 1 (2 for the time limit):

| Refused                                                               | Why                                            |
|-----------------------------------------------------------------------|------------------------------------------------|
| `→`, `:=`, `Define`, `DelVar` and every other command, statements `:` | They store a variable or change the handheld   |
| A call of a name outside a list of built-in functions                 | It could run a program, draw or wait for a key |
| `seq`, `∑`, `∏`, `expr`, `#`, `getKey`, `Wait`, `Request`, `Disp`     | Not on that list: loops, text as code, input   |
| `solve`, `zeros`, `cSolve`, `cZeros`, `nSolve` without bounds         | Use `solve(x^2=2,x)\|x>0 and x<9`              |
| `\|` in any other form                                                | A substitution goes around the size checks     |
| `factor` or `isPrime` of a number of 13 digits or more                | It could run for minutes                       |
| `nCr`, `nPr`, `binomPdf`, `poissPdf` (and cdf) of a number over 9999  | It could run for minutes                       |
| `taylor` of an order over 20                                          | It could run for minutes                       |
| A number power over 10 000 digits, an exponent over 9999              | It could run for minutes                       |
| An exponent over 99 on a name, a power or `!` in an exponent          | It could run for minutes (`expand((x+1)^999)`) |
| Powers of names that could expand to over 2000 terms together         | `expand((a+b+c+d)^99)`, `((x+1)^99)^99`        |
| `!` after a name or a number over 9999                                | It could run for minutes                       |
| `--angle`, `--digits`                                                 | The handheld keeps its own settings            |
| A character with no key (`√`, `∫`, `_`, `[`), over 40 keys            | The keypad cannot type it                      |
| A time limit under what the keys and the answer need                  | About 0.3 s a key, 0.5 s a screenshot, 10 s    |

Until a long evaluation is shown to stop on a USB Esc, the checks refuse every long calculation they can see. The
sizes are values, not digits typed: `factor(10^40+1)` and `2^(9999*9999)` are refused, and so is `factor(x-x+2^128)`,
because every part without a name counts. The checks cannot see everything. A name is a variable of the handheld,
whose value nobody here knows: a large number stored in one can still make a calculation slow.

The expression is typed as `string(EXPR)`, with `exact()` or `approx()` inside for those modes. `^` opens an exponent
on the handheld, so the right arrow leaves it. `/` stays on the line, so brackets keep a fraction together:
`1/2+3` is typed as `string((1/2)+3)`. Before any key, the keys are replayed through Nspire Desktop's model of TI's
entry line; when they do not give the expression back, the call refuses.

### The sequence

`nspire-compute` takes the hardware lock (`flock` on `$XDG_RUNTIME_DIR/nspire-hw.lock`, the lock nspire-driver's
hardware tests take; `NSPIRE_HW_LOCK` names another file) for the whole sequence, and talks to the calculator only
through `nspired`, never USB directly. `nspire` and Nspire Desktop do not take that lock: do not use them on the
handheld during a call. Keys go at the driver's pace (250 ms apart), at most 20 between two screenshots.

| Step | Keys           | The screenshot must show                                          |
|------|----------------|-------------------------------------------------------------------|
| 1    | none           | The home screen with no dialog (the app tiles, the menu gap dark) |
| 2    | `A`            | Not the home screen, and an empty entry line (see below)          |
| 3    | the expression | The Scratchpad in front, the caret behind the typed text          |
| 4    | `Enter`        | A change that holds still, within 10 s                            |
| 5    | `Home`         | The home screen with no dialog                                    |

After any surprise from step 2 on, the sequence follows one rule: one `Esc`, one screenshot, no further key, and a
report that names the step. Step 1 presses nothing, not even `Esc`, because a dialog there is the owner's own. Each
stop saves its screenshot as `stop-*.png` in `$XDG_RUNTIME_DIR/nspire-compute/` and names it. After a call, the home
screen has Calculate selected, whatever was selected before.

Step 2 finds the entry line by the blink of its caret. No text may stand before the caret or right behind it: text left
there (by hand, or by a call stopped while it typed) stops the sequence before it types. A stop in step 3 leaves such
text: open the Scratchpad and delete it by hand. A Scratchpad with no caret, as when a history row is selected, stops
it too. Every run saves the Scratchpad as `A` opened it (`scratchpad-*.png`).

Step 3 checks the screen after each group of at most 20 keys, before the next key goes out. The caret must blink behind
text. Above the entry line stands the history as `A` showed it, moved up when the entry pushes a full page. Below the
entry the page is empty. Anything else, such as a dialog, stops the sequence. The mouse pointer may stand anywhere but
on the caret.

The tests use nspire-driver's simulator: the keys and screenshots go over its link protocol, but it has no Scratchpad,
so the tests draw each screen from a script.

### The answer is an image

The handheld's answer comes back as a picture of the rows that changed at Enter: the entry and its answer. The
command line prints the path of that PNG (`answer-*.png` in `$XDG_RUNTIME_DIR/nspire-compute/`); `--json` gives it as
`image` (base64) and `path`. The MCP tool returns it as an image, with `machine` and no `answer` text. `note` says
what went wrong after the answer had come, as a dialog over the home screen at the end.

A text reader of the answer needs a glyph table made from real screenshots of every glyph. It becomes worth building
when agents call the handheld often enough that reading images is the bottleneck.

The sequence changes `ans` and adds one row to the Scratchpad history. It deletes no history row: which key deletes
one pair is not yet checked on a real handheld.

### The capability

In the shared-compute `config.toml` of each machine a calculator may be plugged into:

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

The CAS layer matches TI's own answers in about nine of ten examples of the reference guide, and gives the right value
in most of the others. Where it differs, it is in form, mostly: see
[nspire-cas](https://github.com/MattFor/nspire-desktop/tree/master/crates/nspire-cas#fidelity) for the list. Known
gaps:

- `deSolve` answers only what Giac solves explicitly; TI also gives implicit solutions.
- Nonlinear systems without a starting guess, and numeric factoring in Auto mode, can give fewer answers than TI.
- Each call is a new problem: nothing carries over between calls, as if each had its own document.
- No Complex format option: the format is Real. Complex input (`@i`) and `cSolve`, `cZeros` give complex answers.
