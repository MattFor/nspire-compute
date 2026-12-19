---
name: nspire-compute
description: Evaluate TI-Nspire CX CAS expressions through the nspire-compute `calculate` tool, on the best free machine of a shared-compute mesh. Use when the user wants exact algebra, calculus, equation solving, matrices, statistics or finance computed, wants an expensive calculation moved off this machine, or wants to know what a TI-Nspire would answer.
---

# TI-Nspire CAS

The `calculate` tool evaluates one TI-Nspire CX CAS expression and returns the answer as the handheld shows it. It runs Nspire Desktop's engine (Giac behind TI's translation layer), unless the call asks for the real handheld.

## Write the expression in TI's syntax

- Calls look like the handheld: `solve(x^2=2,x)`, `factor(x^4-1)`, `expand((x+1)^5)`, `d(sin(x)^2,x)`, `∫(x^2,x,0,1)`, `limit(sin(x)/x,x,0)`, `nCr(52,5)`, `det([[1,2][3,4]])`.
- `sqrt(2)` and `√(2)` both work; `pi` and `π`, `@i` and `𝒊` too. Euler's number is `ℯ` or `exp(1)`: a plain `e` is a variable, as on the handheld. Lists are `{1,2,3}`, matrices `[[1,2][3,4]]`.
- Each call starts with no variables. Join statements with `:` to define and use one: `f(x):=x^2-1:solve(f(x)=0,x)`.
- `|` adds a condition: `solve(x^2=4,x)|x>0`.

## Choose the options

- `mode`: `auto` (default) keeps answers exact unless the input has a decimal; `approx` gives decimals; `exact` keeps fractions and roots.
- `digits`: `float6` (default), `float` (12 significant digits), `float1` to `float12`, `fix0` to `fix12`. `full` in the answer always holds 14 digits when they differ.
- `angle`: `radian` (default), `degree`, `gradian`. `sin(30)` is `1/2` in degrees and stays `sin(30)` in radians.
- The default format is Real: `sqrt(-4)` is `Error: Non-real result`. Use `cSolve`, `cZeros` or `@i` in the input for complex answers.
- `timeout`: 1 to 45 seconds (default 30). An expensive calculation that runs out says so; ask for less, or split it.

## Where it runs

- `where: "auto"` (default) sends the calculation to the best free machine that announces `tool/nspire-compute` on the shared-compute mesh. When the mesh is missing, busy or fails, it computes here and `note` says why. `machine` names the computer that answered.
- `where: "here"` skips the mesh, for a quick check.
- `where: "handheld"` types the expression into a real TI-Nspire's Scratchpad, on the machine it is plugged into. Use it only when the user wants the handheld's own answer: it is slower, and it adds a row to the handheld's history.
  - The machine's owner must turn it on first. A refusal that names `handheld = true` means it is off: tell the user, do not retry.
  - It refuses anything that could store, loop, run a program or change a setting (`:=`, `→`, `Define`, commands, `seq`, unknown function names), `solve` and `zeros` without bounds on the variable (`solve(x^2=2,x)|x>0 and x<9`, the one form of `|` it takes), large numbers in `factor`, powers and `!`, `angle` and `digits`, and characters the keypad has no key for (`√`, `∫`, `_`). Rewrite the expression, or use `auto`.
  - The answer is an image of the handheld's screen rows (the entry and its answer), not text. Read it from the image.
  - A stop names the step ("the handheld stopped at step 2: …"). The handheld got one Esc and nothing more. Do not retry: tell the user what the stop says.

## Read the result

- An error in the expression comes back as TI's message, like `Error: Syntax error` or `Error: Dimension mismatch`, with the machine. Fix the expression; a retry gives the same error.
- `giac is not installed`: the machine has no engine. Tell the user to install `giac` (Void: `xbps-install giac`; Ubuntu: `apt install xcas`).
- An answer over 24 000 bytes is cut, and `cut_from` gives its full length.
- Some answers differ from TI's in form: see the project's `docs/usage.md`. Report the answer as the tool gives it.
