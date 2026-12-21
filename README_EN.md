# Aurtrack

[简体中文](README.md) | **English**

[![CI](https://github.com/Aurtrack/Aurtrack/actions/workflows/ci.yml/badge.svg)](https://github.com/Aurtrack/Aurtrack/actions/workflows/ci.yml)
[![License: GPL v3+](https://img.shields.io/badge/License-GPLv3%2B-blue.svg)](LICENSE)

A free, open-source stereo Digital Audio Workstation (GPL-3.0-or-later) that brings together a **Swiss-drafting blueprint modular desktop UI**, a **fully transparent unified node-graph DSP kernel ("Audio Blender")**, and an **AI-native headless architecture (Desktop, CLI, and MCP sharing the exact same command bus)**.

**Current status:** Milestone 1 (stereo DAW foundation), Milestone 2.1 (unified visual node-graph editor), Milestone 2.2 (timeline automation, real-time audio/MIDI recording & native CLAP plugin GUIs), Milestone 3 (`.aurpreset` packages, standard MIDI I/O, clip fades, lossless track freeze & Cranelift JIT), Milestone 4 (48 public DSP primitives & 15 transparent built-in presets), Milestone 5 (clip splitting, section markers, piano roll quantize/swing/scale-highlight/clipboard & live 24-band FFT spectrum / BS.1770 LUFS metering), and Milestone 6 (Master bus device chain, multi-hop Bus→Bus submix routing & bus meters, 16/24/32-bit & Peak/LUFS-normalized batch stem export, and pure-safe `aurtrack-extension` engine with `Ctrl+K` Command Palette) are all complete, with passing cross-platform CI on Linux, macOS, and Windows.

- License: [GPL-3.0-or-later](LICENSE)
- Contributing: [CONTRIBUTING.md](CONTRIBUTING.md)
- Repository guardrails: [AGENTS.md](AGENTS.md)
- Glossary: [docs/glossary.md](docs/glossary.md)
- Architecture Decision Records: [docs/adr/0000-conventions.md](docs/adr/0000-conventions.md), [docs/adr/0001-architecture-foundation.md](docs/adr/0001-architecture-foundation.md), [docs/adr/0002-cranelift-jit-backend.md](docs/adr/0002-cranelift-jit-backend.md)

## Key Features

### Blueprint Modular Desktop UI (Tauri 2 + Svelte 5)
- **Blender-style recursive split workspaces:** 5 workspace presets (`Layout`, `Edit`, `Mix`, `Devices`, `Nodes`) and 9 dockable, freely splittable panels (`[01] Timeline`, `[02] Tracks`, `[03] Clips`, `[04] Mixer`, `[05] Devices`, `[06] Transport`, `[07] Piano Roll`, `[08] Command Log`, `[09] Node Graph`), with built-in Chinese / English switching.
- **Stereo multitrack arrangement, splitting, markers, fades, track freeze & automation:** Timeline with MIDI clip previews, stereo WAV/FLAC/MP3 waveform peaks, sample-accurate clip splitting at the playhead (`S`, advancing audio frame offsets & splitting crossing MIDI notes), draggable section markers (`M` + quick jump), standard SMF MIDI (`.mid` Format 0/1, 960 PPQ) import/export, 4-curve audio clip fades with draggable handles, in-place lossless track freeze/unfreeze (32-bit float WAV stem + leading PDC trim), expandable **parameter automation lanes** (`Linear / Smooth / Step`, bit-exact against offline export), plus a pro Piano Roll with 12-root × 8-mode scale highlighting & scale snap, grid quantize/swing/deterministic humanize, semitone/octave transpose, and `Ctrl+C/V/D` multi-note clipboard.
- **Real-time audio/MIDI recording & native metronome:** Zero-allocation engine-native metronome (1200 Hz accent / 800 Hz beat, optional `0 / 1 / 2`-bar non-blocking count-in, never leaked into offline exports); `cpal` audio input capture (lock-free `rtrb` ring buffer, automatic resampling, WAV encoding, `blake3`-deduplicated storage) and `midir` external MIDI keyboard input (plus live computer-keyboard/piano-roll capture), per-track record arm (`R`), live input meters, and single-step undo per take.
- **Low-latency mixer, Master FX chain, multi-hop submix routing & live spectrum/LUFS metering:** 60 Hz stereo peak telemetry across tracks, custom buses, and Master, full transparent `NodeGroup` & CLAP mastering chain on Master, acyclic multi-hop Bus→Bus submix routing and sends with multi-hop PDC, zero-RT-cost 24-band ISO log spectrum analyzer (31.5 Hz – 16 kHz), ITU-R BS.1770-4 Momentary/Short-Term/Integrated LUFS & stereo phase correlation meter.
- **Mastering export & batch stems:** Export 16-bit PCM, 24-bit PCM, or 32-bit Float stereo WAV with optional Peak (dBFS) or BS.1770 LUFS normalization (with clipping safety ceiling), quick Full / Loop / Marker range presets, and `render.stems` batch pre/post-fader export for tracks, buses, and Master.

### Unified Visual Node-Graph Editor ("Audio Blender")
- **Dual-layer Geometry-Nodes-style hierarchy:** Top level displays the active track/bus device chain flow (input → transparent `NodeGroup` / CLAP slots → bus/master output). Double-click or press `Tab` on any `NodeGroup` to drill into its internal DSP graph with nested group breadcrumbs.
- **48 public primitives (12 categories) & 15 zero-black-box transparent built-in presets:** Including PolyBLEP square/PWM, PolyBLAMP triangle, full 7-mode RBJ EQ/filters, `math.tanh` soft clipping, envelope follower, stereo-linked soft-knee compressor, and M/S stereo width—every built-in instrument and effect is assembled purely from public primitives so you can inspect, tweak, and learn from it:
  - *Instruments (7):* Transparent Harmonic Piano (`RepeatZone` 8-partial additive synthesis), Basic Synth, Dual-Operator Audio-Rate FM Synth, Transparent PWM Lead (LFO square PWM + triangle sub), Transparent Wide Pad (`RepeatZone` 4-layer detuned saw/triangle + M/S width), Transparent Analog Kick (pitch sweep + bandpass noise click + `tanh` drive), Basic Sampler.
  - *Effects (8):* Transparent 3-Band Parametric EQ (low-shelf / peaking / high-shelf), Transparent Stereo Compressor (soft-knee + parallel dry/wet mix), Transparent Warm Saturator (`tanh` soft clipping + tone lowpass), Stereo Lowpass Filter, Stereo Feedback Delay, Multi-Tap Stereo Reverb (`RepeatZone` 6-tap staggered comb feedback + lowpass damping), Stereo Chorus (dual counter-phase sine LFO modulation), Stereo Gain.
- **Core Blender interactions & safe preset editing:** `Shift+A` categorized fuzzy search add, type-checked Bezier wiring (auto-replace single inputs, drag-to-empty disconnect), marquee multi-select, `Shift+D` duplicate, `Del`/`X` delete, `M` node bypass / wire mute, `Ctrl+G` group selection, `Ctrl+Alt+G` ungroup, `Tab` enter/exit group, `N` inspector & `NodeGroupInterface` editor, `Home`/`F` framing, `RepeatZone` framed boxes with iteration/carry-slot editing, and inline draggable `NumberField`s.
  - Edit built-in presets directly per project, with one-click **Make Single-User** and **Reset to Built-in Default**. Node coordinates and camera state live in a separate `ui_layout.json` sidecar (with deterministic topological auto-layout), keeping `project.json` and the music undo stack 100% pure.
  - **Shareable `.aurpreset` packages & Preset Browser:** Export any `NodeGroup` with all transitive nested subgroups, optional samples, and `ui_layout.json` coordinates into a Zip-Slip-safe `.aurpreset` archive (with automatic `GroupId` conflict remapping, `blake3` sample deduplication, and `preset.*` protection on import). Browse the 15 built-in presets, project groups, and user preset directory from one modal.

### Single-IR DSP Kernel, Cranelift JIT & CLAP Plugin Host
- **Zero-allocation real-time execution & cross-platform JIT:** Core `aurtrack-dsp` remains permanently pure-safe Rust (`#![forbid(unsafe_code)]`) with a block-level SSA graph compiler (constant folding, CSE, LICM) and 64-frame stereo reference executor. The isolated `aurtrack-dsp-jit` crate consumes the exact same `CompiledGraph` IR via Cranelift on `x86_64` and `aarch64`, inlining pure SSA math and stereo routing to native machine code while calling stateful primitives through a zero-`unsafe` trampoline (strictly zero audio-thread heap allocations/deallocations; real-time playback, track freeze, and offline WAV export share the same backend bit-exact; force fallback anytime via `AURTRACK_DSP_BACKEND=interpreter`, and unsupported architectures fall back automatically).
- **Crash-isolated CLAP host & native GUI windows:** Supports both CLAP effects and instruments with an isolated scanner subprocess (`aurtrack-plugin-scanner`) and GUI capability detection. Embeds third-party CLAP plugin GUIs inside bare native OS windows (no WebView occlusion, strictly bound to the OS UI main thread, DPI-aware resizing, `HostTimer` repaints) with lock-free `rtrb` bidirectional parameter sync and gesture-coalesced undo, alongside auto-generated parameter cards and an in-repo headless-testable CLAP GUI fixture.

### Folder Projects & Human–AI Parity (CLI / MCP)
- **Folder projects & safe archives:** `project.json` (pure musical/DSP data) + optional `ui_layout.json` sidecar + `blake3`-deduplicated `media/` + rebuildable `cache/`, plus Zip-Slip-safe `.aurtrack.zip` export/import.
- **85 orthogonal unified commands & pure-safe extensions (`aurtrack-extension` + `Ctrl+K`):** Desktop UI, CLI (`aurtrack`), and MCP (`aurtrack-mcp`) share one static command registry and `schemars`-generated JSON Schemas, synced via 256-bit random Bearer-token localhost IPC with `transaction.batch` atomic undo, `dry_run` preview, and objective audio analysis. The pure-safe `aurtrack-extension` crate runs declarative command macros (`macro`) and timeout/path-jailed external scripts (`process`) under least-privilege permissions (`read_only` / `edit_document` / `render_export`), ships 3 built-in extensions (Mastering Chain, Mix Template, Chord Progression Generator), and integrates into the global `Ctrl+K` Command Palette with auto-generated parameter forms and single-step undo.

## Repository Layout

```text
crates/
  aurtrack-core/          Stereo audio blocks, strongly typed IDs, Tick/Frame clock & BlockProcessor
  aurtrack-graph/         Unified node graph, 48 public primitives (12 categories), validator & 15 transparent presets
  aurtrack-media/         WAV/FLAC/MP3 decode, 16/24/32-bit WAV encode, SMF MIDI I/O, resampling, blake3 & peak mipmaps
  aurtrack-doc/           Folder project model, Master chain, Bus→Bus DAG, automation, markers, fades/freeze & .aurpreset
  aurtrack-dsp/           Block-level SSA compiler, optimizer, reference executor & zero-unsafe JIT ABI
  aurtrack-dsp-jit/       Cranelift native JIT backend (x86_64 / aarch64, isolated unsafe boundary)
  aurtrack-host/          CLAP host (native GUI embedding, param feedback) & isolated scanner binary
  aurtrack-clap-fixture/  In-repo CLAP test fixture (safe GUI gain + polyphonic synth)
  aurtrack-engine/        Multitrack scheduler, multi-hop bus/master PDC, stem rendering, normalization & 24-band FFT/LUFS
  aurtrack-io/            Cross-platform cpal audio I/O & midir external MIDI input
  aurtrack-command/       85 unified orthogonal commands, undo/redo, gesture coalescing & queries
  aurtrack-extension/     Pure-safe extension engine (manifest validation, permissions, Macro/Process & 3 built-in extensions)
  aurtrack-ipc/           127.0.0.1 token-authenticated session server & auto-reconnect client
  aurtrack-runtime/       Runtime composition root, stem export, extension runner, recording & E2E regressions
  aurtrack-cli/           Headless CLI (desktop IPC, --local, --stdin JSONL)
  aurtrack-mcp/           MCP JSON-RPC 2.0 server (exact registry bijection, zero schema drift)
shells/
  desktop/                Tauri 2 desktop shell (tauri-specta bindings, native dialogs & telemetry)
ui/                       Svelte 5 + TypeScript + Vite + Vitest blueprint frontend (zh-CN / en)
docs/                     ADRs and glossary
scripts/                  Guardrail checker & Windows one-click launch scripts
```

## Quick Start & Verification

### Prebuilt Portable Archives
Download the latest portable archive for your platform (`Windows x86_64`, `macOS ARM64`, `macOS x86_64`, `Linux x86_64`) from [GitHub Releases](https://github.com/Aurtrack/Aurtrack/releases). Each archive bundles `aurtrack-desktop`, `aurtrack-plugin-scanner`, `aurtrack` (CLI), `aurtrack-mcp`, and `SHA256SUMS.txt`.

### Build from Source
Prerequisites: Rust 1.89+, Node.js 24+, pnpm 11+ (on Linux also install `libasound2-dev`, `libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`, `patchelf`).

```bash
# 1. Install frontend & hook dependencies
pnpm install

# 2. Check repository guardrails & Rust formatting
pnpm guardrails
cargo fmt --all -- --check

# 3. Frontend type-check, Vitest unit tests & production build
pnpm --dir ui check
pnpm --dir ui test
pnpm --dir ui build

# 4. Clippy, build CLAP test fixture + scanner, and run all Rust tests
cargo clippy --workspace --all-targets -- -D warnings
cargo build -p aurtrack-clap-fixture
cargo build -p aurtrack-host --bin aurtrack-plugin-scanner
cargo test --workspace

# 5. Launch the standalone desktop app (embeds ui/dist by default)
cargo run --release -p aurtrack-desktop
```

On Windows, you can also double-click `scripts/start-desktop.bat` (or pass `-Dev` to `scripts/start-desktop.ps1` for Vite hot reload).

## Roadmap

- **M1 (Done):** Stereo DAW foundation, transparent `NodeGroup` DSP engine, real CLAP host, folder projects, CLI/MCP parity, and Tauri 2 + Svelte 5 desktop app.
- **M2.1 (Done):** Blueprint modular workspaces, dual-layer unified visual node-graph editor (Blender core interactions, `RepeatZone` frames, `ui_layout.json` sidecar), and 9 transparent built-in presets.
- **M2.2 (Done):** Timeline parameter automation lanes (bit-exact, `Linear/Smooth/Step`), real-time audio/MIDI recording & engine-native metronome, and native CLAP plugin GUI windows with bidirectional parameter sync.
- **M3 (Done):** Shareable `.aurpreset` transparent preset packages & Preset Browser, standard SMF MIDI (`.mid`) import/export, 4-curve audio clip fades, in-place lossless track freeze/unfreeze (32-bit float + PDC alignment), and cross-platform Cranelift native JIT backend (`aurtrack-dsp-jit`, `x86_64` / `aarch64`) on the existing block-level SSA IR (76 unified commands).
- **M4 (Done):** 48 public DSP primitives (PolyBLEP square/PWM, PolyBLAMP triangle, full 7-mode RBJ EQ/filters, `math.tanh`, envelope follower, stereo soft-knee compressor, M/S stereo width & `Dynamics` category), 15 zero-black-box transparent presets (adding 3-Band EQ, Parallel Compressor, Warm Saturator, PWM Lead, 4-layer `RepeatZone` Wide Pad & Analog Kick), legacy-project preset auto-seeding, and full Cranelift JIT parity/zero-alloc verification.
- **M5 (Done):** Sample-accurate clip splitting (`clip.split`) & section markers (`marker.*` + `/markers` query), Piano Roll pro tools (`note.quantize` with grid/strength/swing/deterministic humanize, 12-root × 8-mode scale highlighting & snap, transpose, and `Ctrl+C/V/D` multi-note clipboard), and zero-RT-cost 24-band ISO log FFT spectrum analyzer + ITU-R BS.1770-4 Momentary/Short-Term/Integrated LUFS & stereo phase correlation metering (81 unified commands).
- **M6 (Done):** Master bus device chain (`master_devices`), acyclic multi-hop Bus→Bus submix routing & sends (`bus.send_set`, multi-hop PDC, 60 Hz bus live meters), mastering-grade 16/24/32-bit WAV & Peak/BS.1770 LUFS normalization plus batch `render.stems` export, and pure-safe `aurtrack-extension` engine (manifest/permission guardrails, Macro & timeout/path-jailed Process runners, 3 built-in extensions, `extension.list/run`, and global `Ctrl+K` Command Palette; 85 unified commands).
