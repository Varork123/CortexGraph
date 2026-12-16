# CortexGraph

**CortexGraph** is a lightweight, local-first long-term neural memory desktop app and MCP server for AI coding agents (**Claude Desktop**, **Claude Code**, **Cursor**, **VS Code**, and **Antigravity**).

Built with **Rust + Tauri v2 + Svelte 5 + Tailwind CSS v4 + SQLite (`sqlite-vec` + `FTS5`)**, CortexGraph replaces heavy external vector databases and Docker containers with a single portable `.brain` file and real-time synaptic graph visualization.

---

## Key Features

- **Ultra-Lightweight Local Footprint**: No Docker, PostgreSQL, Qdrant, or Electron runtime sidecars. All nodes, edges, full-text indexes, vectors, and revision history live in a single SQLite `.brain` database (`WAL` mode + `busy_timeout`).
- **Token Savings via Hybrid RRF Search**: Combines 384-dimensional vector similarity (`sqlite-vec` `vec0`), lexical BM25 (`FTS5`), and 1–2 hop weighted synapse traversal (`edges`) using **Reciprocal Rank Fusion (RRF)** so agents receive only compact, high-signal context instead of re-reading entire repositories.
- **Cognitive Memory Plasticity**:
  - **Ebbinghaus Forgetting Curve**: $W(t) = W_0 \cdot e^{-\lambda \cdot \Delta t}$ decays unpinned, unused memories over time while `memory_reinforce` strengthens stability and co-activated synapses (Hebbian learning).
  - **Sleep Phase Consolidation**: Merges high-similarity duplicates ($\ge 0.90$ cosine similarity), combines and transfers incoming/outgoing synapses onto the survivor without losing connections, archives low-retention nodes (`< 0.25`), prunes stale edges, and reports tokens saved for future recalls.
- **Non-Destructive Contradiction Detector & Revision History**: When `memory_commit` detects conflicting assertions (e.g., technology swaps, port/parameter changes, or explicit deprecation cues) on an overlapping topic, it preserves the original node, creates a `contradicts` edge, returns structured `contradictionFlags`, and records provenance in `node_revisions`.
- **Live IPC Bridge (`--mcp-stdio` ↔ Desktop UI)**: External `--mcp-stdio` processes stream `SynapsePulse` and `NodeCommitted` events over Windows Named Pipe (`\\.\pipe\cortexgraph-ipc`) / Unix socket (`/tmp/cortexgraph-ipc.sock`) with a 250 ms SQLite `PRAGMA data_version` WAL fallback—animating live pulses, recall traces, contradictions, and saved-token counters in the open GUI.
- **One-Click MCP Installer**: Safely merges the `cortexgraph --mcp-stdio` entry into Claude Desktop, Claude Code, Cursor, VS Code, and Antigravity JSON configs without overwriting existing servers.
- **Portable `.brain` Cartridges & Profiles**: Create blank project/agent brains, switch between recent profiles at runtime, reset active brains, or export/import standalone `.brain` snapshots via SQLite `VACUUM INTO`. External `--mcp-stdio` invocations automatically resolve the active `.brain` from `cartridges.json` (falling back to `default.brain`).
- **Interactive 60 FPS Canvas & Thought Debugger**: HTML5 force-directed graph with layer filters (`all`, `core`, `semantic`, `episodic`, `archive`), live search highlighting, node inspector with revision history, and a collapsible **Recall trace** debugger.

---

## Architecture

```text
cortexgraph/
├── src/                               # Svelte 5 + TypeScript + Tailwind CSS v4
│   ├── lib/
│   │   ├── components/
│   │   │   ├── NeuralCanvas.svelte    # 60 FPS force graph, layer filters, Recall trace
│   │   │   ├── NodeInspector.svelte   # Markdown editor, synapses, revision history
│   │   │   ├── ThoughtBar.svelte      # Interactive recall & node creation bar
│   │   │   ├── RoiHud.svelte          # Token ROI, Ebbinghaus slider, Sleep trigger
│   │   │   ├── CartridgeModal.svelte  # .brain profiles, create, reset, export/import
│   │   │   └── McpModal.svelte        # 1-click MCP config installer
│   │   ├── stores/
│   │   │   └── brainStore.svelte.ts   # Svelte 5 runes store + Tauri IPC/event listeners
│   │   └── types/
│   │       └── graph.ts               # Strict TypeScript domain contracts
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
        │   ├── queries.rs             # RRF hybrid recall, commit + conflict detector
        │   └── cartridges.rs          # Recent .brain profile registry (`cartridges.json`)
        ├── brain/
        │   ├── embedder.rs            # Local 384-dim offline feature-hash embedder
        │   ├── plasticity.rs          # Ebbinghaus decay & Hebbian reinforcement
        │   └── sleep.rs               # Sleep consolidation & synapse merging
        └── mcp/
            ├── server.rs              # JSON-RPC 2.0 (`memory_recall`, `memory_commit`, `memory_reinforce`)
            ├── ipc.rs                 # Named Pipe / Unix socket bridge + 250ms WAL monitor
            └── installer.rs           # Safe JSON merge installer for IDE/agent configs
```

---

## MCP Tools

When invoked with `--mcp-stdio`, `cortexgraph` exposes three JSON-RPC 2.0 MCP tools:

| Tool | Description |
| :--- | :--- |
| `memory_recall` | Hybrid RRF search (`vec_nodes` + `fts_nodes` + 1–2 hop `edges` traversal); emits `synapse_pulse` to the GUI and tracks estimated tokens saved. |
| `memory_commit` | Commits a new neuron (`core`, `semantic`, `episodic`), auto-links related nodes, detects contradictions, and records `node_revisions`. |
| `memory_reinforce` | Boosts stability (`strength`), resets retention to `1.0`, and strengthens connected synapses via Hebbian co-activation. |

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
