# CortexGraph

**CortexGraph** is a lightweight, local-first long-term neural memory desktop app and MCP server for AI coding agents (**Claude Desktop**, **Claude Code**, **Cursor**, **VS Code**, and **Antigravity**).

Built with **Rust + Tauri v2 + Svelte 5 + Tailwind CSS v4 + SQLite (`sqlite-vec` + `FTS5`)**, CortexGraph replaces heavy external vector databases and Docker containers with a single portable `.brain` file and real-time synaptic graph visualization.

---

## Key Features

- **Ultra-Lightweight Local Footprint**: No Docker, PostgreSQL, Qdrant, or Electron runtime sidecars. All nodes, edges, full-text indexes, vectors, and revision history live in a single SQLite `.brain` database (`WAL` mode + `busy_timeout`), and the HUD reports live process RSS/Working Set RAM directly from the OS.
- **Token Savings via Hybrid RRF Search**: Combines 384-dimensional vector similarity (`sqlite-vec` `vec0`), lexical BM25 (`FTS5`), and 1–2 hop weighted synapse traversal (`edges`) using **Reciprocal Rank Fusion (RRF)** so agents receive only compact, high-signal context instead of re-reading entire repositories. Token ROI counters start honestly at `0` on every fresh `.brain`.
- **Cognitive Memory Plasticity**:
  - **Ebbinghaus Forgetting Curve**: $W(t) = W_0 \cdot e^{-\lambda \cdot \Delta t}$ decays unpinned, unused memories over time while `memory_reinforce` strengthens stability and co-activated synapses (Hebbian learning).
  - **Sleep Phase Consolidation**: Merges high-similarity duplicates ($\ge 0.90$ cosine similarity), combines and transfers incoming/outgoing synapses onto the survivor without losing connections, archives low-retention nodes (`< 0.25`), prunes stale edges (respecting a 24h `last_fired_at` cooldown so recently fired synapses never decay prematurely), and reports tokens saved for future recalls.
- **Non-Destructive Contradiction Detector & Revision History**: When `memory_commit` detects conflicting assertions (e.g., technology swaps, port/parameter changes, or explicit deprecation cues) on an overlapping topic, it preserves the original node, creates a `contradicts` edge, returns structured `contradictionFlags`, and records provenance in `node_revisions`. `memory_update` also archives prior versions into `node_revisions` before updating.
- **Live IPC Bridge (`--mcp-stdio` ↔ Desktop UI)**: External `--mcp-stdio` processes stream `SynapsePulse` and `NodeCommitted` events over Windows Named Pipe (`\\.\pipe\cortexgraph-ipc`) / Unix socket (`/tmp/cortexgraph-ipc.sock`) with a 250 ms SQLite `PRAGMA data_version` WAL fallback—animating live pulses, recall traces, contradictions, and saved-token counters in the open GUI.
- **One-Click MCP Installer**: Safely merges the `cortexgraph --mcp-stdio` entry into Claude Desktop, Claude Code, Cursor, VS Code, and Antigravity JSON configs without overwriting existing servers.
- **Portable `.brain` Cartridges & One-Way Obsidian Import**: Create blank project/agent brains, switch between recent profiles at runtime, bind folders for automatic `cwd` resolution, reset active brains, export/import standalone `.brain` snapshots via SQLite `VACUUM INTO`, or migrate an existing Obsidian Vault (`.md` notes, YAML frontmatter, `#tags`, and `[[wikilinks]]` converted into neural edges) in one click.
- **Interactive 60 FPS Canvas, Markdown Reader & Command Palette (`Ctrl+K`)**: HTML5 force-directed graph with smooth wheel zoom, background pan, camera reset/fit, and auto-sleeping physics (`idle` 0% CPU when settled); Read/Edit Markdown inspector with clickable `[[wikilinks]]`; `Ctrl+K` command palette; and a collapsible **Recall trace** debugger.

---

## Architecture

```text
cortexgraph/
├── src/                               # Svelte 5 + TypeScript + Tailwind CSS v4
│   ├── lib/
│   │   ├── components/
│   │   │   ├── CommandPalette.svelte  # Ctrl+K search, action & cartridge switcher
│   │   │   ├── NeuralCanvas.svelte    # Zoom/pan force graph, sleeping physics, Recall trace
│   │   │   ├── NodeInspector.svelte   # Read/Edit Markdown inspector, [[wikilinks]], revisions
│   │   │   ├── ThoughtBar.svelte      # Interactive recall & node creation bar
│   │   │   ├── RoiHud.svelte          # Live OS RAM, token ROI, Ctrl+K, Ebbinghaus, Sleep
│   │   │   ├── CartridgeModal.svelte  # .brain profiles, Obsidian (.md) import, VACUUM INTO
│   │   │   └── McpModal.svelte        # 1-click MCP config installer
│   │   ├── stores/
│   │   │   └── brainStore.svelte.ts   # Svelte 5 runes store + Tauri IPC/event listeners
│   │   ├── types/
│   │   │   └── graph.ts               # Strict TypeScript domain contracts
│   │   └── utils/
│   │       └── markdown.ts            # Safe Markdown & [[wikilink]] renderer
│   └── App.svelte
└── src-tauri/                         # Rust + Tauri v2 backend
    ├── Cargo.toml
    ├── tauri.conf.json
    └── src/
        ├── main.rs                    # GUI entry point & `--mcp-stdio` mode
        ├── lib.rs                     # Tauri commands, IPC/WAL setup & test suite
        ├── db/
        │   ├── mod.rs                 # SQLite + sqlite-vec init, reset, VACUUM INTO
        │   ├── schema.rs              # nodes, edges, fts_nodes, vec_nodes, node_revisions
        │   ├── queries.rs             # RRF hybrid recall, CRUD, RAM metric, conflict detector
        │   ├── importer.rs            # One-way Obsidian Vault (.md) & [[wikilinks]] importer
        │   └── cartridges.rs          # Recent .brain profile registry (`cartridges.json`)
        ├── brain/
        │   ├── embedder.rs            # Local 384-dim offline feature-hash embedder
        │   ├── plasticity.rs          # Ebbinghaus decay & Hebbian reinforcement
        │   └── sleep.rs               # Sleep consolidation with 24h edge decay cooldown
        └── mcp/
            ├── server.rs              # JSON-RPC 2.0 MCP server (9 tools)
            ├── ipc.rs                 # Named Pipe / Unix socket bridge + 250ms WAL monitor
            └── installer.rs           # Safe JSON merge installer for IDE/agent configs
```

---

## MCP Tools

When invoked with `--mcp-stdio`, `cortexgraph` exposes nine JSON-RPC 2.0 MCP tools:

| Tool | Description |
| :--- | :--- |
| `memory_recall` | Hybrid RRF search (`vec_nodes` + `fts_nodes` + 1–2 hop `edges` traversal); emits `synapse_pulse` to the GUI and tracks estimated tokens saved. |
| `memory_commit` | Commits a new neuron (`core`, `semantic`, `episodic`), auto-links related nodes, detects contradictions, and records `node_revisions`. |
| `memory_update` | Updates an existing neuron's title, content, layer, or `pinned` flag while archiving the previous state into `node_revisions`. |
| `memory_delete` | Deletes a neuron by `nodeId` or removes synapse edge(s) between `sourceId` and `targetId`. |
| `memory_reinforce` | Boosts stability (`strength`), resets retention to `1.0`, and strengthens connected synapses via Hebbian co-activation. |
| `memory_sleep` | Runs Sleep Phase consolidation (duplicate merging, synapse transfer, archival, and cooldown-aware edge pruning). |
| `memory_revisions` | Reads immutable contradiction and update history from `node_revisions`. |
| `memory_status` | Inspects active `.brain` counts, tokens saved, and full details/edges for a specific `nodeId`. |
| `memory_cartridge` | Lists `.brain` cartridges, inspects the active profile, switches cartridges, or creates a new isolated brain. |

---

## Development & Verification

### Prerequisites
- **Node.js** (v20+ / npm)
- **Rust** (`stable` toolchain via `rustup`)
- **Platform Tauri v2 dependencies** (Windows: MSVC Build Tools + WebView2; Linux: `libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`, `libssl-dev`)

### Commands

```bash
# Install frontend dependencies
npm install

# TypeScript & Svelte checks + production frontend build
npm run check
npm run build

# Run Rust backend checks, unit/integration tests, and release build
cd src-tauri
cargo check
cargo test
cargo build --release

# Launch desktop app in development mode
cd ..
npm run tauri dev
```

---

## License

MIT
