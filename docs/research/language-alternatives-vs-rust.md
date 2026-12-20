# What `git-diff` would gain from a language other than Rust

Scope note (2026-11-18): this is a point-in-time fact sheet, not a
recommendation. The baseline is the app described in the repo's `README.md`
and `PLAN.md`: one static Linux binary (x86_64/aarch64, musl release,
roughly 1.3-9 MB) that shells out to system `git` for every repository
operation, a ratatui 0.30 + crossterm 0.29 TUI, lazy syntect/two-face
highlighting with 200-line checkpoints, `similar` character diffs, a notify
watcher, one FIFO write worker, a 16 ms frame budget and a 100k-line
first-paint budget. Only Go, Zig, C/C++, TypeScript and Python are
evaluated. "Gain" means concrete for this workload, not generic advocacy;
claims are separated into gains, costs and verdicts.

## Where Rust is the baseline

- Given by the repo docs: no GC, static musl binary, ~25-45 MB RSS, no
  runtime dependency except `git` >= 2.30, ~5-15 ms per git spawn.
- Given: terminal restored on panic by an unwinding guard, `OsStr`
  end-to-end, threads + `mpsc` instead of an async runtime.
- Ratatui is an immediate-mode renderer that diffs buffers each frame;
  `run()` handles init/restore and panic hooks
  [ratatui docs](https://docs.rs/ratatui/latest/ratatui/).
- Two-face embeds TextMate syntaxes and themes for syntect, ~0.6 MiB for
  the full extra set, with Oniguruma or pure-Rust `fancy-regex` backends
  [two-face docs](https://docs.rs/two-face/latest/two_face/).
- `OsString` represents arbitrary platform byte strings, not just UTF-8
  [OsString docs](https://doc.rust-lang.org/std/ffi/struct.OsString.html);
  `catch_unwind` only catches *unwinding* panics, not aborts
  [catch_unwind docs](https://doc.rust-lang.org/std/panic/fn.catch_unwind.html).

## Go

### Gains

- **Git library option:** `go-git` is a pure-Go git implementation with
  plumbing and porcelain APIs, used by large projects
  [go-git](https://github.com/go-git/go-git). It could remove subprocess
  spawns on read paths if exact CLI semantics were negotiable.
- **Subprocess contract maps cleanly:** `os/exec` does not invoke a shell,
  supports `CommandContext` cancellation and `WaitDelay`, and gives typed
  exit errors [os/exec docs](https://pkg.go.dev/os/exec). That matches the
  repo's argv-only, no-shell, timeout-and-cancel contract.
- **TUI toolkit:** Bubble Tea provides an Elm-style `Init`/`Update`/`View`
  model, a cell-based renderer, color downsampling, high-fidelity
  keyboard/mouse and native clipboard support
  [Bubble Tea](https://github.com/charmbracelet/bubbletea). The pure-renderer
  refactor the repo wants would be idiomatic here.
- **Static/cross builds without musl gymnastics:** `GOOS`/`GOARCH` target
  selection means Go is "always cross-compiling", and `CGO_ENABLED=0`
  builds without cgo [Go source install](https://go.dev/doc/install/source).
  Both release targets come from one toolchain.
- **Unicode width:** `go-runewidth` supplies `wcwidth`-style cell widths,
  including ambiguous East Asian width behavior
  [go-runewidth](https://github.com/mattn/go-runewidth).
- **Parsing alternative:** tree-sitter has an official Go binding and a C11
  dependency-free runtime [tree-sitter](https://tree-sitter.github.io/tree-sitter/),
  if replacing TextMate grammars with AST grammars were acceptable.

### Costs / where Rust still wins

- **GC vs the 16 ms frame budget:** the Go runtime ships with every binary
  and includes a tracing, non-moving GC; documented latency sources include
  brief stop-the-world phase transitions, 25% CPU taken by the mark phase,
  user goroutines assisting the GC, and root scanning stops
  [Go GC guide](https://go.dev/doc/gc-guide). The repo tolerates no GC
  pauses in the render loop.
- **Tuning is a trade, not a removal:** `GOGC` and the soft `GOMEMLIMIT`
  trade CPU against memory, and the guide warns against baking a memory
  limit into CLI/desktop tools with unknown inputs
  [Go GC guide](https://go.dev/doc/gc-guide). That makes the 25-45 MB RSS
  target harder to promise.
- **Binary size:** the runtime is compiled into the program
  [Go GC guide](https://go.dev/doc/gc-guide), so matching the ~1.3 MB
  `--no-default-features` build is unlikely without careful tuning.
- **Git fidelity:** `go-git` states it aims to be fully compatible but that
  git is too large for one library to implement all features, with a
  separate compatibility document
  [go-git](https://github.com/go-git/go-git). The CLI-only choice for hooks,
  filters, CRLF and credentials would be traded away.
- **Theme/grammar parity:** no first-party Go port of the VS Code TextMate
  engine was verified; the authoritative implementations are TypeScript
  [vscode-textmate](https://github.com/microsoft/vscode-textmate) and
  [Shiki](https://github.com/shikijs/shiki), while Rust gets them through
  syntect/two-face [two-face docs](https://docs.rs/two-face/latest/two_face/).

**Best fit for:** a rewrite prioritizing fast TUI iteration and simple
concurrency, accepting GC jitter and using the git CLI only where exact
semantics matter.

## Zig

### Gains

- **Distribution is the strongest case:** a stripped, single-threaded
  `ReleaseSmall` Zig hello-world is ~9.8 KiB and `ldd` reports "not a
  dynamic executable"; cross-compiling to Windows, macOS and aarch64-linux
  needs no separate cross toolchain
  [Zig overview](https://ziglang.org/learn/overview/). Zig ships musl and
  can build it from source for `-target x86_64-linux-musl`
  [Zig overview](https://ziglang.org/learn/overview/).
- **No GC and no hidden control flow:** Zig has no hidden allocations or
  hidden control flow, explicit allocator parameters on allocating standard
  library functions, and `defer`/`errdefer` for deterministic cleanup
  [Zig overview](https://ziglang.org/learn/overview/). That maps well to
  the app's terminal guard and FIFO worker.
- **Errors are values:** error sets are exhaustively switchable, optionals
  replace null pointers, and safety checks exist in Debug and ReleaseSafe
  [Zig reference](https://ziglang.org/documentation/master/). This gives a
  Rust-like "no ignored failure" discipline without a borrow checker.
- **C interop for the hard libraries:** `@cImport` imports C headers
  directly, so tree-sitter's pure C11 runtime
  [tree-sitter](https://tree-sitter.github.io/tree-sitter/) or notcurses'
  C API [notcurses](https://github.com/dankamongmen/notcurses) can be used
  without bindings; notcurses lists a Zig wrapper example
  [notcurses](https://github.com/dankamongmen/notcurses).
- **Byte-exact paths:** Zig string literals are byte arrays, non-UTF-8 bytes
  can be embedded with `\xNN`, and indexing returns bytes whether or not
  they are valid UTF-8
  [Zig reference](https://ziglang.org/documentation/master/).
- **Build modes:** Debug, ReleaseSafe, ReleaseFast and ReleaseSmall can be
  mixed down to scope granularity
  [Zig overview](https://ziglang.org/learn/overview/).

### Costs / where Rust still wins

- **No verified ratatui equivalent:** the widget/renderer layer would have
  to be written or obtained through C interop such as notcurses, which
  depends on terminfo, libunistring and a UTF-8 locale
  [notcurses](https://github.com/dankamongmen/notcurses).
- **Theme/grammar gap:** tree-sitter is an incremental AST parser, not a
  TextMate grammar engine with scope specificity
  [tree-sitter](https://tree-sitter.github.io/tree-sitter/); VS Code's own
  interpreter is TypeScript
  [vscode-textmate](https://github.com/microsoft/vscode-textmate). Rust
  already ships these via syntect/two-face
  [two-face docs](https://docs.rs/two-face/latest/two_face/).
- **Manual allocator plumbing:** every allocating standard library call
  takes an allocator and the programmer must handle allocation failure
  [Zig overview](https://ziglang.org/learn/overview/); Rust gets RAII with
  less ceremony.
- **Pre-1.0 churn:** the current stable release is 0.17.1 and a 0.18.0-dev
  master build is published [Zig download](https://ziglang.org/download/),
  so a long-lived app pins to a moving language.
- **Memory-safety story is narrower than Rust's:** Zig's safety checks are
  build-mode dependent [Zig overview](https://ziglang.org/learn/overview/),
  whereas Rust's non-`unsafe` code is safe by default.

**Best fit for:** the smallest possible static binary with hard latency
ceilings, when the team is willing to own the UI and theming stack.

## C/C++

### Gains

- **A capable terminal layer exists:** notcurses is a C library for complex
  TUIs with threads, native Unicode built on Extended Grapheme Clusters,
  24-bit color, terminfo portability, and C++ and Python bindings in-tree
  [notcurses](https://github.com/dankamongmen/notcurses).
- **RAII can protect the terminal in C++:** RAII binds resource lifetime to
  object lifetime and unwinds in reverse acquisition order, including on
  exceptions and early returns
  [cppreference RAII](https://en.cppreference.com/w/cpp/language/raii).
  That covers the panic/restore invariant if exceptions are enabled.
- **C interop for parsing:** tree-sitter's runtime is pure C11 and
  dependency-free by design
  [tree-sitter](https://tree-sitter.github.io/tree-sitter/), so incremental
  highlighting can be embedded with no FFI layer.
- **Git plumbing is available if wanted:** libgit2 has mature bindings in
  other languages; pygit2 is explicitly "bindings to the libgit2 shared
  library" [pygit2](https://github.com/libgit2/pygit2). The CLI-only
  decision is a policy choice, not a platform limitation.
- **Static output is achievable:** Zig can compile C to a static musl
  executable with `ldd` reporting "not a dynamic executable"
  [Zig overview](https://ziglang.org/learn/overview/), so a C core can ship
  without a glibc floor.

### Costs / where Rust still wins

- **No memory safety on adversarial input:** the repo's baseline requires
  memory safety on untrusted repos; Rust's `OsString`/safe-code default
  [OsString docs](https://doc.rust-lang.org/std/ffi/struct.OsString.html)
  has no direct C equivalent, and C++ RAII addresses lifetimes but not
  bounds or aliasing
  [cppreference RAII](https://en.cppreference.com/w/cpp/language/raii).
- **notcurses has real runtime requirements:** terminfo 6.1+, libunistring,
  a generated UTF-8 locale, correct `TERM`/`COLORTERM`, terminal
  interrogation on startup, and `notcurses_stop()` on all exit paths
  including fatal signals
  [notcurses](https://github.com/dankamongmen/notcurses). That is a larger
  deployment contract than "binary + git".
- **No first-party TextMate/Dark+ stack:** VS Code's grammar engine is a
  separate TypeScript library
  [vscode-textmate](https://github.com/microsoft/vscode-textmate);
  tree-sitter only supplies parse trees
  [tree-sitter](https://tree-sitter.github.io/tree-sitter/). Rust consumes
  both as crates [two-face docs](https://docs.rs/two-face/latest/two_face/).
- **Exception/RAII discipline is opt-in:** RAII only works when resources
  are held by RAII classes with automatic storage duration
  [cppreference RAII](https://en.cppreference.com/w/cpp/language/raii); C
  requires manual teardown on every path.
- **Unwinding edge:** Rust's unwind guard is explicitly limited to unwinding
  panics
  [catch_unwind docs](https://doc.rust-lang.org/std/panic/fn.catch_unwind.html),
  but C++ unwinding into C callbacks and C longjmp-style cleanup are
  separate failure modes that RAII does not by itself solve
  [cppreference RAII](https://en.cppreference.com/w/cpp/language/raii).

**Best fit for:** a team that already owns a C/C++ TUI and theme stack and
wants maximum control over size and latency.

## TypeScript (Node / Bun / Deno)

### Gains

- **Largest ecosystem gain, and the most specific one:** `vscode-textmate`
  is the TextMate grammar interpreter used in VS Code, with an explicit
  per-line `ruleStack`, Oniguruma regex dialect and JSON/PLIST grammars
  [vscode-textmate](https://github.com/microsoft/vscode-textmate). Shiki is
  a TextMate-grammar-based highlighter
  [Shiki](https://github.com/shikijs/shiki). This is closer to the app's
  reference than a reimplementation.
- **TUI toolkit:** Ink is a React renderer for CLIs with Yoga/Flexbox
  layout, hooks, and `contentOffsetX`/`contentOffsetY` scroll primitives
  that handle split wide characters
  [Ink](https://github.com/vadimdemedes/ink). Component boundaries would
  make the five surfaces and the pure renderer easy to refactor.
- **Git options:** `isomorphic-git` is a pure-JS git implementation with no
  native addons and a large command surface
  [isomorphic-git](https://github.com/isomorphic-git/isomorphic-git), while
  Node's `child_process` can keep the current CLI contract.
- **Parsing:** tree-sitter publishes official Node.js and Wasm bindings
  [tree-sitter](https://tree-sitter.github.io/tree-sitter/).
- **Single-file builds exist:** `bun build --compile` bundles the app and a
  copy of the Bun runtime, with `--target=bun-linux-x64`/`bun-linux-arm64`
  cross-compilation
  [Bun executables](https://bun.com/docs/compiler/executables). Deno's
  `deno compile` embeds into a stripped `denort`, cross-compiles to all
  listed targets, and can embed assets with `--include`
  [Deno compile](https://docs.deno.com/runtime/reference/cli/compile/).
  Node supports single-executable apps by injecting a prepared blob into
  the `node` binary
  [Node SEA](https://nodejs.org/api/single-executable-applications.html).
- **Type safety for refactoring:** all three compile TypeScript, whose type
  system is an extra layer on top of JavaScript checked at compile time, not
  a runtime or memory-safety guarantee comparable to Rust's ownership model
  [TypeScript for JS programmers](https://www.typescriptlang.org/docs/handbook/typescript-in-5-minutes.html).

### Costs / where Rust still wins

- **GC and tail latency:** compiled executables still run on a JS engine
  with a GC; Node's SEA docs expose `useSnapshot` and `useCodeCache`
  specifically to reduce startup cost
  [Node SEA](https://nodejs.org/api/single-executable-applications.html),
  and Deno warns that its QuickJS backend has no JIT and lower
  startup/memory but slower compute
  [Deno compile](https://docs.deno.com/runtime/reference/cli/compile/).
  Neither removes pauses from the 16 ms frame path.
- **Binary size and runtime:** Bun's executable contains a copy of the Bun
  runtime
  [Bun executables](https://bun.com/docs/compiler/executables); Deno's
  binary embeds `denort`
  [Deno compile](https://docs.deno.com/runtime/reference/cli/compile/);
  Node SEA is a `node` binary with an injected blob
  [Node SEA](https://nodejs.org/api/single-executable-applications.html).
  All three are far from the ~1.3-9 MB target.
- **Cold-start caveats:** Bun moves file reads, path resolution, parsing
  and transpilation from runtime to build time
  [Bun executables](https://bun.com/docs/compiler/executables); Deno's
  `--self-extracting` mode adds first-run extraction, disk use, higher
  memory and tamper risk
  [Deno compile](https://docs.deno.com/runtime/reference/cli/compile/).
- **Platform/support limits:** Node says SEA is CI-tested only on Windows,
  macOS arm64 and Linux excluding Alpine and s390x, and native addons must
  be written to a real temp file before loading
  [Node SEA](https://nodejs.org/api/single-executable-applications.html).
  The app's Linux x86_64/aarch64 targets are covered, but musl/Alpine is not.
- **Git fidelity:** isomorphic-git aims for 100% interoperability but must
  bring its own filesystem and HTTP client
  [isomorphic-git](https://github.com/isomorphic-git/isomorphic-git); that
  is a different contract from using the user's `git` with its hooks and
  credentials.
- **Byte-exact paths are not a first-class string type** in JS; contrast
  Rust's `OsString`, which exists specifically to represent non-UTF-8
  platform strings
  [OsString docs](https://doc.rust-lang.org/std/ffi/struct.OsString.html).

**Best fit for:** a TS-first team that values exact VS Code grammar/theme
fidelity and component-based UI more than binary size and tail latency.

## Python

### Gains

- **TUI toolkit with tests built in:** Textual is a Python application
  framework with a widget gallery, layout system and advanced testing
  framework; it is async under the hood but does not force async
  [Textual](https://github.com/Textualize/textual). That maps well to the
  app's headless `--frame` snapshot suite.
- **Syntax highlighting available, with a caveat:** Pygments supports over
  500 languages and text formats
  [Pygments](https://github.com/pygments/pygments). It is not TextMate-based,
  but it removes the need to implement highlighting.
- **Git options:** pygit2 provides libgit2 plumbing bindings
  [pygit2](https://github.com/libgit2/pygit2); `subprocess` can preserve
  the current CLI-only design.
- **Non-UTF-8 paths are handled:** Python uses `surrogateescape` so
  undecodable bytes become U+DCxx and round-trip back, with
  `os.fsencode`/`os.fsdecode` as the explicit conversion points
  [Python os docs](https://docs.python.org/3/library/os.html).
- **GIL can be disabled:** CPython 3.13+ supports a free-threaded build
  where the GIL is disabled, allowing threads to run in parallel
  [free-threading HOWTO](https://docs.python.org/3/howto/free-threading-python.html).
  That is relevant to the watcher, FIFO writer and sync jobs.

### Costs / where Rust still wins

- **Free-threading is not free:** the free-threaded build adds ~1-8%
  single-thread overhead on pyperformance (macOS aarch64 to x86-64 Linux),
  uses a larger object header (`None` 32 vs 16 bytes on AMD64), defers frees
  via QSBR, and its mimalloc heaps can delay returning memory to the OS
  [free-threading HOWTO](https://docs.python.org/3/howto/free-threading-python.html).
  C extensions may re-enable the GIL
  [free-threading HOWTO](https://docs.python.org/3/howto/free-threading-python.html).
- **GC/interpreter in the frame path:** CPython's free-threaded build still
  uses GC, with "biased reference counting" and deferred reference counting
  for some object types
  [free-threading HOWTO](https://docs.python.org/3/howto/free-threading-python.html);
  this is the clearest conflict with a 16 ms budget and no GC pauses.
- **Highlighting latency is explicitly unbounded:** Pygments states it
  provides no guarantees on execution time, that some regexes cause
  catastrophic backtracking, and that users should terminate it after a
  short timeout
  [Pygments](https://github.com/pygments/pygments). That is a bad fit for
  the 100k-line first-paint target and adversarial files.
- **Distribution is weakest:** no first-party single-binary compiler appears
  in the CPython docs consulted; official free-threaded installers are
  still interpreter builds
  [free-threading HOWTO](https://docs.python.org/3/howto/free-threading-python.html),
  so the "binary + git" runtime contract is lost.
- **RSS target:** the free-threaded build typically uses more memory than
  the default build
  [free-threading HOWTO](https://docs.python.org/3/howto/free-threading-python.html),
  pushing past the 25-45 MB target.

**Best fit for:** a prototype or internal tool where Python is already
installed and the latency/size budgets can be relaxed.

## Cross-cutting findings

- **The moat is the git contract, not the language.** Native git libraries
  exist in every alternative
  ([go-git](https://github.com/go-git/go-git),
  [pygit2](https://github.com/libgit2/pygit2),
  [isomorphic-git](https://github.com/isomorphic-git/isomorphic-git)), but
  each is a reimplementation with compatibility caveats, while the app's
  stated reason for shelling out is exact hooks/filters/CRLF/credentials
  semantics. Any gain here is a loss elsewhere.
- **Grammar fidelity favors TypeScript; packaging favors Go/Zig/Rust.** The
  authoritative TextMate engine is TypeScript
  [vscode-textmate](https://github.com/microsoft/vscode-textmate) and Shiki
  builds on it [Shiki](https://github.com/shikijs/shiki), but Rust already
  embeds a compatible stack via syntect/two-face
  [two-face docs](https://docs.rs/two-face/latest/two_face/) while Go and
  Zig can only reach for AST parsers
  [tree-sitter](https://tree-sitter.github.io/tree-sitter/).
- **GC-free plus no runtime is where Rust, Zig and C/C++ win.** Go's GC
  latency sources [Go GC guide](https://go.dev/doc/gc-guide), JS engine
  startup mitigations
  [Node SEA](https://nodejs.org/api/single-executable-applications.html),
  and CPython's free-threading overhead
  [free-threading HOWTO](https://docs.python.org/3/howto/free-threading-python.html)
  all sit directly in the 16 ms frame path. Zig's explicit allocators and
  build modes are the only comparable model
  [Zig overview](https://ziglang.org/learn/overview/).
- **Static distribution is solvable in three ways.** Go gets it with
  `CGO_ENABLED=0` and `GOOS`/`GOARCH`
  [Go source install](https://go.dev/doc/install/source), Zig gets it with
  first-class cross builds and bundled musl
  [Zig overview](https://ziglang.org/learn/overview/), and Rust gets it via
  musl CI (repo baseline); Bun/Deno/Node ship a runtime inside the
  executable
  [Bun executables](https://bun.com/docs/compiler/executables)
  [Deno compile](https://docs.deno.com/runtime/reference/cli/compile/)
  [Node SEA](https://nodejs.org/api/single-executable-applications.html).
- **Robustness splits cleanly.** Rust's `OsString`
  [OsString docs](https://doc.rust-lang.org/std/ffi/struct.OsString.html)
  and limited unwind guard
  [catch_unwind docs](https://doc.rust-lang.org/std/panic/fn.catch_unwind.html)
  are matched in spirit by C++ RAII
  [cppreference RAII](https://en.cppreference.com/w/cpp/language/raii) and
  Zig `defer`/`errdefer`
  [Zig overview](https://ziglang.org/learn/overview/), but only Rust
  combines that with safe-by-default handling of adversarial input.

## Source notes

Primary sources actually fetched and checked for this fact sheet:

- Go toolchain and cross-compilation:
  [Installing Go from source](https://go.dev/doc/install/source)
- Go GC design, GOGC/GOMEMLIMIT and latency:
  [A Guide to the Go Garbage Collector](https://go.dev/doc/gc-guide)
- Go subprocess API: [pkg.go.dev/os/exec](https://pkg.go.dev/os/exec)
- Pure-Go git implementation: [go-git/go-git](https://github.com/go-git/go-git)
- Go TUI framework:
  [charmbracelet/bubbletea](https://github.com/charmbracelet/bubbletea)
- Go terminal cell width:
  [mattn/go-runewidth](https://github.com/mattn/go-runewidth)
- Zig features, static builds and cross-compilation:
  [Zig overview](https://ziglang.org/learn/overview/)
- Zig error handling, optionals and safety:
  [Zig language reference](https://ziglang.org/documentation/master/)
- Zig release status: [Zig download](https://ziglang.org/download/)
- C11 incremental parser and official bindings:
  [Tree-sitter](https://tree-sitter.github.io/tree-sitter/)
- C terminal library:
  [dankamongmen/notcurses](https://github.com/dankamongmen/notcurses)
- C++ resource-lifetime semantics:
  [cppreference RAII](https://en.cppreference.com/w/cpp/language/raii)
- Rust TUI baseline: [docs.rs/ratatui](https://docs.rs/ratatui/latest/ratatui/)
- Rust highlighting baseline:
  [docs.rs/two-face](https://docs.rs/two-face/latest/two_face/)
- Rust OS strings:
  [std::ffi::OsString](https://doc.rust-lang.org/std/ffi/struct.OsString.html)
- Rust panic boundary:
  [std::panic::catch_unwind](https://doc.rust-lang.org/std/panic/fn.catch_unwind.html)
- VS Code's TextMate engine:
  [microsoft/vscode-textmate](https://github.com/microsoft/vscode-textmate)
- TextMate-based JS highlighter: [shikijs/shiki](https://github.com/shikijs/shiki)
- React TUI renderer: [vadimdemedes/ink](https://github.com/vadimdemedes/ink)
- Pure-JS git implementation:
  [isomorphic-git/isomorphic-git](https://github.com/isomorphic-git/isomorphic-git)
- Bun standalone executables: [Bun docs](https://bun.com/docs/compiler/executables)
- Deno compiled binaries:
  [Deno docs](https://docs.deno.com/runtime/reference/cli/compile/)
- Node single-executable applications:
  [Node.js docs](https://nodejs.org/api/single-executable-applications.html)
- TypeScript's type system scope:
  [TypeScript for JavaScript Programmers](https://www.typescriptlang.org/docs/handbook/typescript-in-5-minutes.html)
- Python TUI framework:
  [Textualize/textual](https://github.com/Textualize/textual)
- Python highlighter and its timing caveat:
  [pygments/pygments](https://github.com/pygments/pygments)
- Python libgit2 bindings: [libgit2/pygit2](https://github.com/libgit2/pygit2)
- Python filesystem byte handling:
  [Python os module](https://docs.python.org/3/library/os.html)
- Python free-threaded builds:
  [Python free-threading HOWTO](https://docs.python.org/3/howto/free-threading-python.html)
