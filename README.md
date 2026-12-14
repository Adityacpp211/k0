 # K0 — Master Architecture & Implementation Plan

**Document type:** Product + technical architecture blueprint  
**Version:** 1.0  
**Status:** Proposed architecture — implementation decisions should be validated with short technical spikes  
**Date:** 13 December 2026  
**Product:** K0, a native, cross-platform, Rust-first collaborative IDE

> This document is the source-of-truth blueprint for planning K0. It describes a recommended architecture, not an audit of an existing repository. The project should be built incrementally as a modular monolith first; distributed services, plugins, remote execution, and advanced collaboration should only be added when the core IDE is stable.

---

## 1. Product definition

### 1.1 Vision

K0 is a fast, native desktop development environment built primarily in Rust. It combines a serious code editor, project/workspace tools, an integrated terminal, language intelligence, and real-time collaboration in one application. The experience should feel focused and responsive for an individual developer while allowing a team to join a shared coding session without switching to a browser-based editor.

### 1.2 Product principles

1. **Local-first:** opening, editing, searching, saving, and running a project must work without an internet connection.
2. **Native Rust application:** the desktop application and its core services are Rust. Compilers, shells, debuggers, language servers, and other developer tools may be external processes because they are part of the user's development environment.
3. **Collaboration is a layer, not the foundation:** the editor must be useful in single-user mode before networking is introduced.
4. **One document model:** UI editing, undo/redo, syntax updates, LSP changes, autosave, and collaboration must operate through a shared document/buffer API.
5. **Explicit trust boundaries:** sharing source code must not silently share terminal access, environment variables, credentials, or arbitrary command execution.
6. **Small, testable modules:** use a Cargo workspace with clear crate boundaries, not a collection of independently deployed microservices.
7. **Progressive capability:** ship a narrow, reliable MVP and add advanced IDE features only after measuring real performance and usability.

### 1.3 Target platforms

- Windows 10/11 (x64 initially)
- Linux (x86_64 initially; package for common distributions)
- macOS (Apple Silicon and Intel where dependency support permits)

The UI and platform layers must isolate operating-system-specific behavior. Do not promise identical terminal behavior across operating systems; provide a consistent API over platform-specific PTY implementations.

### 1.4 Primary users and usage modes

| Mode | Description | Initial priority |
|---|---|---:|
| Solo workspace | One developer opens and edits a local project | P0 |
| Host session | A developer shares a workspace/session and approves participants | P1 |
| Join session | A participant joins using an invite code or LAN address | P1 |
| Remote collaboration | People collaborate over the internet through a relay | P2 |
| Shared terminal / remote execution | A participant explicitly requests access to another machine's terminal | P3; separate security project |

### 1.5 Non-goals for the first release

- Replacing Git or acting as a complete source-control hosting service.
- Running code in a cloud sandbox.
- Automatically sharing terminals, environment variables, secrets, or local credentials.
- Supporting every language-specific debugger at launch.
- A browser-based editor or a web frontend.
- A large plugin marketplace before the core extension boundary is stable.
- Requiring Kubernetes, Kafka, NATS, or a hosted backend for basic collaboration.

---

## 2. Recommended architecture at a glance

**Recommended shape:** a Rust Cargo workspace containing one desktop application, a set of internal libraries, and (later) an optional Rust relay/session server. The desktop application is a modular monolith. Internal modules communicate through typed commands, events, and traits. The UI is an adapter over application state; it does not own editor or collaboration business logic.

```mermaid
flowchart TB
    User[Developer]
    subgraph Desktop[K0 Desktop — Rust]
        UI[UI Shell / Floem]
        App[Application State & Commands]
        WS[Workspace Service]
        DOC[Document & Buffer Engine]
        EDIT[Editor View / Input]
        SYNTAX[Syntax Engine]
        LSP[Language Intelligence]
        TERM[Terminal Manager]
        COLLAB[Collaboration Engine]
        NET[Session Transport]
        STORE[Settings & Metadata Store]
        PLATFORM[OS / Process Adapters]
        UI <--> App
        App <--> WS
        App <--> DOC
        UI <--> EDIT
        EDIT <--> DOC
        DOC --> SYNTAX
        DOC <--> LSP
        App <--> TERM
        DOC <--> COLLAB
        COLLAB <--> NET
        App <--> STORE
        WS <--> PLATFORM
        TERM <--> PLATFORM
        NET <--> PLATFORM
    end
    Disk[(Local project files)]
    Tools[Shells, compilers, language servers, debuggers]
    Peer[Other K0 clients]
    User --> UI
    WS <--> Disk
    PLATFORM <--> Tools
    NET <--> Peer
```

### 2.1 Core architectural rule

The UI must never directly mutate files, launch arbitrary processes, or send raw network packets. It dispatches typed application actions. Application services coordinate domain services. Domain services expose narrow APIs and emit typed events. Platform adapters perform operating-system work behind interfaces.

### 2.2 Main runtime responsibilities

| Layer | Owns | Must not own |
|---|---|---|
| UI shell | Layout, widgets, theme, focus, keyboard routing, view state | File persistence, CRDT internals, raw sockets, process policy |
| Application | Commands, orchestration, active workspace/session state, user-facing errors | Rendering details or OS-specific system calls |
| Workspace | Project tree, file operations, ignore rules, filesystem watcher | Editor widget state |
| Document engine | Buffers, edits, selections, undo/redo, dirty state, document identity | Network transport or window layout |
| Editor view | Rendering and input-to-edit translation | Being a second source of document truth |
| Language intelligence | LSP process lifecycle, requests, diagnostics, symbols | Direct UI mutations |
| Terminal | PTY lifecycle, output stream, resize, input policy | Automatically exposing host terminal to collaborators |
| Collaboration | Shared text state, presence, permissions, reconnection | Arbitrary command execution |
| Transport | Connection, framing, authentication, retry/backoff | Interpreting source code semantics |
| Storage | Preferences, recent projects, local metadata, durable sync queue | Replacing plain project files as source content |
| Platform | OS paths, keychain, process spawning, PTY, file dialogs | Product/domain decisions |

---

## 3. Technology decisions

The following is the recommended starting stack. Keep dependencies behind internal interfaces so that a library can be replaced without rewriting the application. Pin compatible crate versions in `Cargo.lock`; review updates deliberately rather than following every release automatically.

| Concern | Recommended choice | Role / decision notes |
|---|---|---|
| Language | Rust stable | All first-party desktop and service code |
| GUI | Floem | Native Rust UI candidate. Keep it inside `k0-ui`; because it is pre-1.0, isolate the API and run a layout/input prototype before committing to a large UI implementation. |
| Text shaping/rendering | COSMIC Text | Low-level text shaping, layout, and rendering foundation. It is not by itself a complete IDE editor; K0 still needs its own editing model, commands, selections, and viewport. |
| Text buffer | Ropey | Rope-based Unicode text storage for efficient editing and large documents. Use a single canonical buffer per open document. |
| Syntax parsing | Tree-sitter | Incremental syntax trees and syntax-aware features. Add language grammars as separate dependencies. |
| Async runtime | Tokio | Background tasks, networking, timers, process coordination, and async I/O. Keep UI-thread work separate from blocking tasks. |
| PTY | portable-pty | Cross-platform pseudo-terminal abstraction. Validate Windows, Linux, and macOS resize/exit behavior early. |
| Collaboration | Yrs | Rust CRDT implementation compatible with the Yjs model; use shared text updates for concurrent editing and Awareness for presence/cursors. |
| Transport | WebSocket over TLS | Reliable message stream for LAN and remote sessions. Start with host-relayed sessions; do not build a peer mesh in the MVP. |
| LSP | LSP protocol types + an LSP client adapter | Launch language servers as child processes and communicate over stdio. Evaluate `async-lsp` in a spike; otherwise implement the small client transport around `lsp-types`. Do not use `tower-lsp` as if it were an IDE client; it is primarily a language-server implementation framework. |
| File watching | notify | Detect external file changes and reconcile them into open buffers. Debounce and ignore K0's own write events. |
| Local metadata | SQLite via rusqlite or SQLx | Settings, recent projects, workspace metadata, and durable collaboration queue. Project source files remain ordinary files. |
| Serialization | serde + TOML/JSON | TOML for human-edited configuration; versioned JSON or binary payloads for protocol messages. |
| Logging | tracing + tracing-subscriber | Structured logs, spans, diagnostics, and crash reports with secrets redacted. |
| Error handling | thiserror for library errors; anyhow at application boundaries | Typed errors within modules; contextual errors at orchestration boundaries. |
| Secrets | OS credential store/keyring adapter | Store tokens and private keys outside project files and logs. |

### 3.1 Important library caveats

- **Floem:** treat as a replaceable rendering shell until a vertical-slice prototype validates accessibility, text input, IME, clipboard, windowing, high-DPI behavior, and editor-scale layouts. Do not spread Floem types through domain crates.
- **COSMIC Text:** validate that the version chosen can support the editor features needed by K0. Keep a thin `TextRenderer` adapter so the buffer model is independent from the rendering implementation.
- **Yrs:** use a state-vector handshake for initial synchronization, then stream incremental updates. Yrs updates merge concurrent edits, but application-level authorization, file operations, persistence, and reconnection are still K0 responsibilities.
- **LSP:** an LSP server is an external process. K0 is the LSP client. Keep the process manager and protocol adapter separate from editor UI.
- **PTY:** shells differ between platforms. A portable API reduces platform branching but does not remove the need for platform-specific integration tests.
- **NATS / Kafka:** do not add either to the first architecture. A WebSocket session relay is enough for the initial product. A message broker is only justified if a future hosted service needs durable fan-out across many server instances.

### 3.2 Technical spikes required before full implementation

1. Floem + COSMIC Text: render a scrolling source file with selection, caret, clipboard, IME, and high-DPI support.
2. Ropey + Tree-sitter: apply edits, update parse trees incrementally, and translate offsets reliably.
3. LSP: launch `rust-analyzer`, complete initialize/shutdown, publish diagnostics, and handle document versions.
4. PTY: launch a shell, stream output, accept input, resize, and terminate cleanly on all target OSes.
5. Yrs: two local processes concurrently edit the same Unicode text and converge after messages are reordered, duplicated, or temporarily disconnected.
6. Network security: pair clients with an invite token and verified TLS identity; reject unauthenticated and oversized messages.

---

## 4. Cargo workspace and repository structure

Use a single repository and Cargo workspace. Start with a limited number of crates. Split a module into its own crate when it has a stable public API, independent tests, or a meaningful platform/security boundary—not merely to make the folder tree look large.

```text
k0/
├── Cargo.toml
├── Cargo.lock
├── rust-toolchain.toml
├── README.md
├── LICENSE
├── CONTRIBUTING.md
├── .gitignore
├── .editorconfig
├── rustfmt.toml
├── clippy.toml
│
├── apps/
│   ├── k0-desktop/
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── main.rs
│   │       ├── bootstrap.rs
│   │       └── app_wiring.rs
│   └── k0-relay/                 # Later: optional remote relay service
│       ├── Cargo.toml
│       └── src/main.rs
│
├── crates/
│   ├── k0-domain/                # IDs, entities, permissions, shared types
│   ├── k0-app/                   # Commands, events, orchestration, app state
│   ├── k0-ui/                    # Floem views, components, themes, commands
│   ├── k0-workspace/             # Filesystem, project tree, file ops, watcher
│   ├── k0-document/              # Rope buffers, edits, selections, undo/redo
│   ├── k0-editor/                # Editor behavior, viewport, input, renderer adapter
│   ├── k0-language/              # Tree-sitter, LSP client/process manager
│   ├── k0-terminal/              # PTY manager, terminal sessions, output buffers
│   ├── k0-collab/                # Yrs documents, awareness, session state
│   ├── k0-protocol/              # Versioned network message schemas
│   ├── k0-transport/             # WebSocket, TLS, reconnect, framing
│   ├── k0-storage/               # SQLite, settings, migrations, local queue
│   └── k0-platform/              # OS adapters, paths, keyring, process/PTY adapters
│
├── assets/
│   ├── icons/
│   ├── fonts/
│   └── themes/
│       ├── graphite-violet.toml
│       ├── arctic-light.toml
│       ├── midnight-blue.toml
│       └── forest-terminal.toml
│
├── docs/
│   ├── architecture/
│   │   ├── decisions/
│   │   ├── protocol/
│   │   └── threat-model.md
│   ├── development/
│   └── release/
│
├── tests/
│   ├── integration/
│   ├── collaboration/
│   ├── fixtures/
│   └── cross-platform/
│
├── scripts/
│   ├── dev.ps1
│   ├── dev.sh
│   ├── test-all.ps1
│   └── test-all.sh
│
└── packaging/
    ├── windows/
    ├── linux/
    └── macos/
```

### 4.1 Dependency direction

```mermaid
flowchart BT
    Domain[k0-domain]
    App[k0-app]
    UI[k0-ui]
    Workspace[k0-workspace]
    Document[k0-document]
    Editor[k0-editor]
    Language[k0-language]
    Terminal[k0-terminal]
    Collab[k0-collab]
    Protocol[k0-protocol]
    Transport[k0-transport]
    Storage[k0-storage]
    Platform[k0-platform]
    UI --> App
    App --> Domain
    App --> Workspace
    App --> Document
    App --> Editor
    App --> Language
    App --> Terminal
    App --> Collab
    App --> Storage
    Workspace --> Domain
    Document --> Domain
    Editor --> Document
    Editor --> Domain
    Language --> Document
    Collab --> Document
    Collab --> Protocol
    Transport --> Protocol
    Workspace --> Platform
    Terminal --> Platform
    Storage --> Platform
```

Rules:

- `k0-domain` contains simple types and policies; it must not depend on the GUI, filesystem, database, or network.
- `k0-app` is the composition/orchestration layer. It may depend on service interfaces, but other crates should not depend on `k0-app`.
- `k0-ui` depends on application-facing commands and read-only view models. It must not be the owner of business state.
- `k0-document` must not depend on Floem, the network stack, or SQLite.
- `k0-collab` may depend on document abstractions and Yrs, but must not know about widgets.
- `k0-transport` handles bytes and connections. It must not make editor decisions.
- `k0-platform` is the only place where OS-specific APIs should be concentrated.
- Avoid cyclic crate dependencies. Use traits and message types at boundaries.

---

## 5. Core subsystem design

### 5.1 UI shell and window system

**Responsibilities**

- Main window, title bar, menus, command palette, activity rail, explorer, editor tabs, panel layout, status bar, dialogs, and notifications.
- Theme selection and persisted layout.
- Keyboard shortcuts and focus management.
- View models derived from application state.

**Initial workspace layout**

1. Activity rail: Explorer, Search, Source Control (later), Extensions (later), Settings.
2. Explorer: workspace tree, files, folders, context actions.
3. Editor: tabs, breadcrumbs, code viewport, minimap (optional), diagnostics, selections, collaborator cursors.
4. Bottom panel: terminal, problems, output, logs.
5. Collaboration side panel: session status, participants, permissions, chat/activity (chat can be deferred).
6. Status bar: current file, language, line/column, encoding, line endings, indentation, sync state.

**State separation**

- Persistent state: theme, panel sizes, open workspace, recent projects, keybindings.
- Session state: active tab, selected files, panel visibility, current workspace/session.
- Document state: text, version, dirty state, selections, undo history.
- Remote presence: collaborator cursor, selection, display name, color, last-seen time.

Do not store source text inside a Floem signal or widget tree. Widgets subscribe to document/application snapshots and dispatch commands.

### 5.2 Workspace and filesystem service

**Responsibilities**

- Open/close project roots.
- Enumerate a workspace tree with ignore rules (`.gitignore`, K0 ignore rules, hidden-file policy).
- Create, rename, move, delete, and reveal files/folders.
- Search filenames and file contents.
- Watch filesystem changes.
- Resolve canonical paths and prevent path traversal outside the workspace root.

**Key models**

- `WorkspaceId`
- `WorkspaceRoot`
- `WorkspaceEntry` (file or directory, stable identity where possible)
- `FileUri` / canonical path wrapper
- `FileOperation` (create, rename, move, delete)
- `WorkspaceSnapshot` (manifest for initial collaboration transfer)

**Important behavior**

- The filesystem is authoritative for saved files; the open document buffer is authoritative for unsaved in-memory edits.
- An external file modification must be detected and reconciled. If the buffer is clean, reload it. If dirty, show a conflict/reload/compare flow; never silently destroy unsaved edits.
- K0's own writes should be tagged or tracked so the watcher does not recursively re-import them as external changes.
- Block path traversal and symlink escapes when applying remote file operations.
- Exclude `.git`, build output, dependency caches, secrets, and ignored files from collaboration snapshots by default.

### 5.3 Document and buffer engine

This is the most important subsystem. Every open file must have exactly one canonical in-memory document model, regardless of how many UI views or collaborators are attached to it.

**Responsibilities**

- Load file content into a Ropey buffer.
- Apply insert/delete/replace operations.
- Maintain cursor and selection positions.
- Undo/redo locally and define behavior for remote edits.
- Track dirty state and document versions.
- Provide snapshots and incremental edit events to syntax, LSP, save, and collaboration services.
- Convert between byte, character, line/column, and UTF-16 offsets.

**Suggested interfaces (conceptual)**

```rust
pub struct DocumentId(/* stable id */);
pub struct DocumentVersion(pub u64);

pub struct TextEdit {
    pub range: TextRange,
    pub inserted_text: String,
    pub origin: EditOrigin,
}

pub enum EditOrigin {
    LocalUser,
    RemotePeer,
    LanguageServer,
    UndoRedo,
    ExternalFileChange,
}

pub trait DocumentService {
    fn open(&self, file: FileUri) -> Result<DocumentId>;
    fn apply_edit(&self, id: DocumentId, edit: TextEdit) -> Result<DocumentVersion>;
    fn snapshot(&self, id: DocumentId) -> Result<DocumentSnapshot>;
    fn save(&self, id: DocumentId) -> Result<()>;
}
```

The exact code may differ; the important point is that editing is expressed through typed edits and events rather than direct mutation from widgets.

**Editing pipeline**

```mermaid
sequenceDiagram
    participant User
    participant View as Editor View
    participant Doc as Document Engine
    participant Syntax as Tree-sitter
    participant LSP as LSP Client
    participant CRDT as Yrs Collaboration
    participant Disk as Workspace / Disk
    User->>View: Type character
    View->>Doc: Apply TextEdit
    Doc-->>View: Updated snapshot/version
    Doc->>Syntax: Incremental edit
    Doc->>LSP: didChange (versioned)
    Doc->>CRDT: Local CRDT transaction
    Doc->>Disk: Mark dirty / schedule save
    CRDT-->>Doc: Remote updates when received
    Doc-->>View: Render updated text + remote presence
    User->>View: Save
    View->>Doc: Save command
    Doc->>Disk: Atomic write to file
```

**Critical correctness details**

- Pick one internal offset convention and document it. A practical option is Ropey's character indexing for safe Unicode editing, with explicit adapters for UTF-8 byte offsets and LSP UTF-16 positions.
- Keep line-ending and encoding metadata where required. Do not assume every file is UTF-8.
- Do not block the UI thread for full-file parsing, disk scans, LSP requests, or network synchronization.
- Large files may require a read-only or reduced-feature mode until the editor is optimized.
- Undo/redo must define how remote edits interact with local history. Do not blindly undo another participant's edit.

### 5.4 Editor view and rendering

**Responsibilities**

- Render text, line numbers, selections, caret, diagnostics, syntax styles, inlay hints, and collaborator cursors.
- Translate keyboard/mouse/clipboard input into document commands.
- Handle scrolling, wrapping, viewport virtualization, and multi-cursor behavior (multi-cursor can be later).
- Maintain view-specific state such as scroll position and selection; do not own document text.

**Rendering pipeline**

1. Request the visible line/range snapshot from the document engine.
2. Obtain syntax spans from Tree-sitter and semantic tokens/diagnostics from LSP.
3. Map text spans to render attributes.
4. Shape and lay out visible text through the text-rendering adapter.
5. Overlay selections, caret, diagnostics, and remote presence.

**MVP editor features**

- Open/save files, tabs, line numbers, selection, caret, keyboard navigation, clipboard, search in file, syntax highlighting, undo/redo, dirty indicator, diagnostics.
- Defer code folding, multi-cursor, minimap, diff editor, advanced completion UI, and large-file optimizations until the core input/edit/save path is stable.

### 5.5 Syntax engine

Use Tree-sitter for incremental parsing and syntax structure. Syntax highlighting should be a derived view of the canonical document, not a replacement for LSP semantic information.

**Responsibilities**

- Select grammar by file extension or language override.
- Parse initial content in a worker task.
- Apply `InputEdit` changes after each document edit.
- Produce syntax spans for the visible region.
- Recover gracefully from parse errors and incomplete code.

**Phased language support**

1. Rust
2. C and C++
3. Python and JavaScript/TypeScript
4. Java and other requested languages

Ship only grammars that can be licensed and maintained appropriately.

### 5.6 Language intelligence (LSP)

LSP should be a process-backed service. Each workspace may run one language server process per language/workspace combination, subject to server capability and configuration.

**Responsibilities**

- Discover configured language server executable and arguments.
- Spawn the process with controlled environment and working directory.
- Perform initialize, initialized, shutdown, and exit lifecycle.
- Send document open/change/close notifications with correct versioning.
- Handle completion, hover, definition, references, rename, formatting, code actions, diagnostics, and semantic tokens as supported.
- Restart a crashed server with bounded backoff and report useful errors.

**MVP scope**

- Rust first, using `rust-analyzer` if installed or explicitly configured.
- Diagnostics, hover, go to definition, and completion are the first visible features.
- Do not silently download or execute language servers. Installation and updates must be user-controlled or clearly consented to.

**Important:** `tower-lsp` is useful for implementing language servers; an IDE needs an LSP client. Keep a distinct client abstraction and validate `async-lsp` or a smaller `lsp-types`-based implementation in the technical spike.

### 5.7 Terminal subsystem

**Responsibilities**

- Create a local PTY and launch the user's configured shell.
- Stream stdout/stderr, accept input, resize terminal, detect process exit, and terminate safely.
- Support multiple terminal tabs and workspace working directory.
- Provide shell profile configuration per operating system.

**Security default**

A terminal is local to the participant's own machine. Joining a collaboration session must not grant access to another participant's terminal. Shared terminal or host-run commands are a separate feature requiring explicit permission, confirmation, audit trail, and revocation.

**Implementation notes**

- Use `portable-pty` behind an internal trait.
- PTY I/O must run off the UI thread.
- Bound output buffering; avoid retaining unlimited terminal history in memory.
- Sanitize terminal escape handling and ensure output cannot invoke application-level commands.

### 5.8 Collaboration subsystem

**MVP collaboration model**

Use a **host-coordinated session with CRDT-based document updates**. The host controls admission and session permissions. All clients run their own editor, local language tools, and local terminal. The host relays collaboration messages; do not build a peer-to-peer mesh at the start.

**Responsibilities**

- Create and close a session.
- Generate invite credentials and approve/deny join requests.
- Track participants, roles, presence, and permissions.
- Maintain Yrs documents for shared open files.
- Synchronize initial state and stream subsequent updates.
- Broadcast awareness state such as cursor, selection, display name, and activity.
- Reconnect and reconcile after temporary network failure.
- Persist enough local state to recover pending updates after restart.

**CRDT boundaries**

- Use Yrs for concurrent text editing in shared documents.
- Use Awareness for ephemeral state such as online status and cursor position.
- Do not put terminal output, secrets, settings, or arbitrary application state into a text CRDT.
- Workspace file operations (create/rename/delete) are separate, validated protocol commands. They need their own permission checks and conflict behavior.

**Initial join flow**

1. Host opens a project and selects **Host Session**.
2. K0 creates a cryptographically random invite token and a short display code. The short code is only a locator; the token is the credential.
3. Host chooses LAN or remote connection mode and sets a role/permission policy.
4. Guest enters the invite code/address and a display name.
5. Host sees a join request and approves or denies it.
6. Both clients negotiate protocol version and session identity.
7. Guest receives a workspace manifest and the permitted initial file snapshot, or confirms that an equivalent local workspace is already open.
8. Open documents perform a Yrs state-vector synchronization, then incremental updates begin.
9. Awareness updates broadcast presence and cursor positions.
10. On disconnect, the client retains local edits and reconnects with backoff; state vectors and update exchange reconcile missed changes.

**Workspace synchronization strategy**

For the MVP, scope collaboration to files explicitly opened/shared in the session and require participants to open the same project or accept a filtered initial snapshot. Expand to complete file-tree replication only after path validation, ignore rules, file operation conflict handling, and large-file transfer are tested. Never automatically send `.env`, private keys, credentials, build caches, or ignored files.

**Session permissions**

| Capability | Viewer | Editor | Host |
|---|---:|---:|---:|
| View shared files | Yes | Yes | Yes |
| Edit shared buffers | No | Yes | Yes |
| See participant presence | Yes | Yes | Yes |
| Request file operation | No | Yes, subject to policy | Yes |
| Approve participants | No | No | Yes |
| Change session permissions | No | No | Yes |
| Share local terminal | No | No | Host must explicitly enable a future controlled feature |

**Conflict policy**

- Concurrent text edits are merged by Yrs.
- File-level operations use explicit operation IDs and host validation.
- If an external tool modifies a file that is open in a shared session, reconcile the external modification as a document update or surface a conflict; do not silently replace the CRDT state.
- If a participant is disconnected, keep their local unsent edits and reconcile when they reconnect. Do not discard unacknowledged updates.

### 5.9 Network transport and protocol

**Transport choice**

Start with WebSocket over TLS. A single host-relayed session is easier to debug, authorize, and secure than a fully meshed peer-to-peer topology. LAN sessions and remote sessions should use the same versioned application protocol.

**Protocol envelope (conceptual)**

```json
{
  "protocol_version": 1,
  "session_id": "opaque-session-id",
  "message_id": "unique-message-id",
  "sender_id": "participant-id",
  "kind": "document_update",
  "sent_at_ms": 0,
  "payload": "binary-or-encoded-payload"
}
```

The actual implementation can use a binary encoding for CRDT payloads and structured encoding for control messages. All fields must be validated before processing.

**Message categories**

- `hello` / `hello_ack` — protocol compatibility and session identity.
- `join_request` / `join_decision` — admission.
- `participant_joined` / `participant_left` — roster events.
- `workspace_manifest` / `file_snapshot` — permitted workspace metadata/content.
- `document_sync_step1` / `document_sync_step2` / `document_update` — CRDT synchronization.
- `awareness_update` — cursors and presence.
- `file_operation_request` / `file_operation_result` — validated workspace operations.
- `ping` / `pong` — liveness.
- `session_close` / `permission_changed` — session lifecycle.

**Transport requirements**

- Protocol version negotiation and backward compatibility policy.
- Maximum frame/message sizes and per-participant rate limits.
- Authentication on every new connection; authorization on every privileged message.
- Bounded queues and backpressure.
- Exponential reconnect backoff with jitter.
- Sequence numbers or message IDs for replay detection and deduplication where required.
- No secrets or full source code in ordinary logs.

**Future remote mode**

Add a small Rust relay service only when internet collaboration is needed. It should relay encrypted/authorized session traffic and assist connection establishment; it should not become a mandatory dependency for solo mode or LAN sessions. Use an optional relay rather than building a complex cloud control plane prematurely.

### 5.10 Storage and persistence

**Source of truth**

- Saved source files: local filesystem.
- Unsaved open documents: in-memory document engine, with recovery journal/autosave support.
- Preferences, recent workspaces, UI state, session history, and local sync metadata: SQLite.
- Collaboration CRDT updates: persisted local queue/snapshot metadata sufficient for crash recovery and reconnect, with retention limits.

**SQLite tables (initial proposal)**

- `settings(key, value, updated_at)`
- `recent_workspaces(id, path, last_opened_at)`
- `workspace_state(workspace_id, state_json, updated_at)`
- `open_documents(document_id, workspace_id, uri, last_known_version, recovery_path)`
- `session_history(session_id, workspace_id, role, started_at, ended_at)`
- `pending_sync(session_id, document_id, update_id, payload, created_at)`
- `schema_migrations(version, applied_at)`

Keep the SQLite schema versioned with migrations. Do not store normal project source files in the database.

**Save strategy**

- Save to a temporary file in the same directory, flush as appropriate, then atomically replace the target where the platform supports it.
- Preserve file permissions where practical.
- Display save errors without clearing the dirty flag.
- Debounce autosave if enabled; explicit save must always work.
- Crash recovery should restore unsaved text as a recovery buffer, not silently overwrite the last saved file.

### 5.11 Settings, themes, and keybindings

Theme tokens should be data-driven rather than hard-coded into every widget. The Figma theme concepts can map into four theme files:

- Graphite Violet (default)
- Arctic Light
- Midnight Blue
- Forest Terminal

Each theme should define semantic tokens: background, panel, elevated panel, text, muted text, border, accent, success, warning, danger, selection, editor foreground/background, terminal palette, and collaborator colors. Ensure accessibility contrast and color-independent status indicators.

Keybindings should be configurable and platform-aware. Store user overrides separately from defaults so an application update does not overwrite custom shortcuts.

---

## 6. Data flow and event model

### 6.1 Application command/event loop

A UI action becomes an application command. The command handler validates state and invokes the relevant service. Services emit events. Application state updates, then the UI renders a new view model.

```mermaid
flowchart LR
    Input[User action] --> Command[Typed application command]
    Command --> Validate[Validate permissions / state]
    Validate --> Service[Domain service]
    Service --> Event[Typed domain event]
    Event --> State[Update app state / projections]
    State --> View[Refresh UI view model]
    Service --> Effects[Async side effects]
    Effects --> Event
```

Examples of commands:

- `OpenWorkspace(path)`
- `OpenDocument(uri)`
- `ApplyTextEdit(document_id, edit)`
- `SaveDocument(document_id)`
- `StartTerminal(workspace_id, shell_profile)`
- `HostSession(policy)`
- `RequestJoin(invite)`
- `ApproveParticipant(participant_id, role)`
- `LeaveSession`

Examples of events:

- `WorkspaceOpened`
- `DocumentOpened`
- `DocumentChanged`
- `DocumentSaved`
- `DiagnosticsUpdated`
- `TerminalStarted` / `TerminalExited`
- `ParticipantJoined` / `ParticipantLeft`
- `RemoteDocumentUpdateApplied`
- `SyncStateChanged`

### 6.2 Task and thread policy

- UI thread: layout, rendering, focus, short command dispatch, lightweight view-model updates.
- Tokio tasks: networking, LSP I/O, async timers, collaboration, background coordination.
- Blocking worker pool: filesystem scans, large file reads/writes, parsing workloads that block, compression, and CPU-heavy operations.
- PTY reader tasks: independent bounded streams per terminal.
- Never hold a UI lock while awaiting network, process, or disk I/O.
- Use bounded channels and cancellation tokens for long-lived tasks; every workspace/session close must cancel and join its child tasks cleanly.

### 6.3 Backpressure and bounded memory

Every stream must have a maximum buffer size. Terminal output, LSP notifications, workspace scans, remote document updates, and log buffers must not grow indefinitely. When a consumer falls behind, batch/coalesce events where semantics permit or pause producers; never silently drop edits that are required for document correctness.

---

## 7. Security and privacy architecture

Security is a product feature because collaboration allows another person to interact with a local development environment.

### 7.1 Threat model

Protect against:

- Unauthorized users joining a session.
- A participant sending malformed or oversized protocol messages.
- A participant attempting to escape the shared workspace with a malicious path or symlink.
- A participant triggering file writes or deletes they are not authorized to perform.
- Accidental disclosure of `.env` files, tokens, SSH keys, private certificates, or build credentials.
- Unexpected remote command execution or terminal access.
- Session invite leakage and replay.
- Secrets appearing in logs, crash reports, telemetry, or workspace snapshots.

### 7.2 Required controls

1. Use cryptographically secure random invite tokens. A short human-readable code must not be treated as the secret itself.
2. Require host approval by default. Allow revoking a participant immediately.
3. Verify the host identity/fingerprint for LAN pairing; use TLS for all network sessions.
4. Enforce authorization on the host for every file and session-control operation.
5. Validate and canonicalize every path. Reject path traversal, unexpected absolute paths, and symlink escapes.
6. Exclude secret files and ignored paths from workspace snapshots by default; display the share scope before a snapshot is sent.
7. Never share local terminal sessions or environment variables by default.
8. Treat language servers, shells, compilers, and workspace tasks as local child processes with explicit executable paths and controlled environment handling.
9. Apply frame-size limits, rate limits, protocol version checks, and defensive deserialization.
10. Redact tokens, passwords, environment values, and sensitive paths from logs.
11. Store credentials in the operating system's credential storage where available.
12. Make session state visible: who is connected, what role they have, what is being shared, and whether sync is healthy.

### 7.3 Permission checks

Permissions must be enforced in `k0-app`/`k0-collab` service boundaries, not only by hiding a button in the UI. A malicious client can call protocol messages directly. The host is responsible for checking the sender identity, role, workspace scope, and operation policy before applying a request.

### 7.4 Remote execution policy

Remote execution is **out of scope for MVP**. A future implementation must be a distinct capability with:

- A clear request/approval step.
- An allowlisted command or task definition where possible.
- Visible target machine and working directory.
- No implicit access to interactive shell history, secrets, or environment.
- Per-session audit history and immediate revocation.
- No hidden execution when opening a workspace or joining a session.

---

## 8. Performance and reliability targets

These are initial engineering targets to test and refine on reference hardware; they are not guarantees.

| Area | Initial target | Measurement |
|---|---|---|
| App startup | Reach usable empty window quickly; target under 3 seconds on reference hardware | Cold-start timing |
| UI responsiveness | Keep normal interactions near a 16 ms frame budget | Frame-time profiling |
| Typing latency | Local edit should feel immediate; target under 50 ms input-to-render in normal files | Instrument input/edit/render timestamps |
| Syntax updates | Parse only affected regions where supported | Parse duration by file size |
| Save | No UI freeze; show explicit failure and retain dirty state | Fault-injection tests |
| Collaboration | Local LAN updates should feel near real-time; set measurable p95 after prototype | End-to-end update latency |
| Reconnect | Recover after a brief network loss without losing local edits | Network interruption tests |
| Memory | Bound terminal, log, and network queues | Long-running soak tests |
| Stability | No panic on malformed remote input or unavailable external tools | Fuzzing and fault tests |

Profile before optimizing. Do not prematurely implement a custom renderer or distributed storage layer without measurements.

---

## 9. Testing strategy

### 9.1 Unit tests

- Text edit application, Unicode offsets, selection transforms, undo/redo.
- Dirty state, document versions, save serialization.
- Path normalization, ignore rules, symlink boundary checks.
- Protocol serialization/deserialization and permission policy.
- Session state transitions and participant roles.
- Theme token loading and fallback behavior.

### 9.2 Integration tests

- Open, edit, save, close, and reopen files.
- External file modification while clean and while dirty.
- LSP startup, diagnostics, shutdown, crash, and restart.
- PTY start/input/output/resize/exit.
- Session host/join/approve/deny/leave.
- Two-client concurrent edits to the same Unicode document.
- Duplicate, delayed, and reordered collaboration messages.
- Client disconnect/reconnect with pending local edits.

### 9.3 Property and stress tests

- CRDT convergence for randomized edit sequences across 2–8 peers.
- Unicode and offset-conversion properties.
- Path traversal and malformed protocol fuzzing.
- Large files and rapid edit bursts.
- Long-running terminal output and reconnect soak tests.
- Randomized open/close/save operations while background tasks are active.

### 9.4 Cross-platform matrix

Run CI on Windows, Linux, and macOS for core crates. Test GUI smoke paths and PTY behavior on real runners or dedicated test machines where available. Do not claim cross-platform support solely because `cargo check` passes on one operating system.

### 9.5 Quality gates

- `cargo fmt --check`
- `cargo clippy --workspace --all-targets -- -D warnings` (relax only with documented exceptions)
- `cargo test --workspace`
- Dependency/license review
- Security and serialization fuzz tests for network-facing code
- No secrets in repository, fixtures, or logs

---

## 10. Build roadmap

The sequence below is intentional. Do not begin with distributed collaboration before the editor's core document path is reliable.

### Phase 0 — Architecture and technical validation

**Build:** Cargo workspace skeleton, CI, minimal window, Floem/COSMIC Text spike, Ropey/Tree-sitter spike, PTY spike, LSP spike, Yrs two-process spike.  
**Exit criteria:** a technical decision record for each key library; no blocker in text input, Unicode, PTY, or CRDT convergence.

### Phase 1 — Native IDE shell

**Build:** main window, title bar, theme loader, activity rail, explorer, editor tabs, bottom panel, status bar, settings persistence.  
**Exit criteria:** app opens a local workspace, displays its file tree, opens a text file, and persists basic UI settings.

### Phase 2 — Real editor core

**Build:** canonical Ropey document model, selection/caret, keyboard editing, clipboard, undo/redo, save, dirty indicator, file watcher, Tree-sitter syntax highlighting, search in file.  
**Exit criteria:** edit/save/reopen correctness for Unicode files; external-change handling does not lose unsaved edits; UI remains responsive.

### Phase 3 — Developer tools

**Build:** local terminal, process lifecycle, shell profiles, LSP process manager, Rust language support, diagnostics, hover, go to definition, completion.  
**Exit criteria:** terminal works on target OSes; `rust-analyzer` can attach to a workspace and provide basic language intelligence without blocking typing.

### Phase 4 — Collaboration foundation

**Build:** session host/join UI, invite token, participant roster, host approval, versioned protocol, TLS transport, Yrs shared text, Awareness cursors, reconnect, sync status.  
**Exit criteria:** two separate machines can collaborate on one open document; concurrent edits converge; participant revocation works; terminal is not shared.

### Phase 5 — Workspace collaboration hardening

**Build:** filtered workspace snapshots, validated file operations, path safety, conflict UI for external changes, larger participant tests, durable pending-update recovery.  
**Exit criteria:** joiners receive only permitted files; malicious paths are rejected; disconnect/reconnect does not lose committed edits.

### Phase 6 — Release quality

**Build:** installers/package definitions, app icon, crash handling, update strategy, accessibility checks, performance profiling, documentation, release channels.  
**Exit criteria:** repeatable Windows/Linux/macOS builds; clean install/uninstall; smoke test checklist passes.

### Phase 7 — Advanced features (only after MVP)

Candidates: Git integration, multi-cursor, diff/merge editor, chat, code review/annotations, debugger integration, plugin API, remote relay deployment, shared task runner, controlled remote terminal, extension marketplace.

---

## 11. MVP feature boundary

A realistic first public MVP should include:

- Native desktop app for the first two target platforms, with the third validated in parallel.
- Open folder and explorer tree.
- Editor tabs and reliable text editing.
- Syntax highlighting for Rust, C/C++, and Python (or start with Rust only if schedule is tight).
- Save, dirty indicator, undo/redo, find in file.
- One local integrated terminal.
- Rust LSP basics through `rust-analyzer`.
- Four themes with semantic design tokens.
- Host/join session over LAN.
- Invite approval and viewer/editor roles.
- Real-time shared editing of open documents and collaborator cursors.
- Reconnection without dropping local pending updates.
- Local terminals remain private.

**Do not call it MVP-ready** until concurrent document edits, path security, and reconnect behavior have been tested on at least two separate machines.

---

## 12. Key architecture decisions (ADRs)

| ADR | Decision | Rationale | Revisit when |
|---|---|---|---|
| ADR-001 | Modular monolith in one Cargo workspace | Fast iteration, simple builds, strong module boundaries without distributed-system overhead | A component needs independent scaling or deployment |
| ADR-002 | Local-first source files | Offline capability and compatibility with existing developer tools | A separate hosted workspace product is explicitly required |
| ADR-003 | One canonical document model | Prevents editor, LSP, save, and collaboration state from drifting | Only if a concrete design limitation appears |
| ADR-004 | Floem isolated to UI crate | Allows UI framework replacement and contains pre-1.0 API risk | Technical spike reveals blocking gaps |
| ADR-005 | Ropey buffer + Tree-sitter syntax | Separates text storage from syntax structure | Profiling identifies a concrete issue |
| ADR-006 | Yrs for shared text; Awareness for presence | Purpose-built concurrent editing and ephemeral presence | Interoperability or scale tests reveal limits |
| ADR-007 | Host-relayed WebSocket sessions | Simple admission, authorization, and debugging model | Relay cost/latency or scale requires another topology |
| ADR-008 | Local-only terminal by default | Prevents unintended remote execution and data exposure | A separately threat-modeled remote execution feature is approved |
| ADR-009 | SQLite for metadata, filesystem for source | Avoids turning an IDE into a custom project database | Recovery/metadata needs materially change |
| ADR-010 | No NATS/Kafka in MVP | Avoids infrastructure that does not solve an MVP problem | Multi-instance hosted relay needs durable broker fan-out |

---

## 13. Major risks and mitigations

| Risk | Why it matters | Mitigation |
|---|---|---|
| GUI framework integration gaps | Native code editor interactions are more demanding than ordinary forms | Build an editor vertical slice before implementing all screens; isolate Floem |
| Text rendering/editor complexity | Caret, selection, Unicode, IME, scrolling, and large files are difficult | Separate document model from renderer; test text input early |
| Unicode offset bugs | LSP, Ropey, Tree-sitter, and CRDT layers use different offset conventions | Centralize conversion helpers; property-test them |
| CRDT and file-save mismatch | In-memory collaboration state can diverge from saved disk files | Define one save pipeline and external-change reconciliation; test crash recovery |
| Platform PTY differences | Shell startup and resize behavior vary by OS | Use portable-pty behind an adapter; maintain OS-specific tests |
| LSP process instability | Servers may crash, hang, or emit large output | Timeouts, cancellation, restart policy, bounded output, clear diagnostics |
| Session abuse | A guest may attempt unauthorized file operations or exploit parsing | Host-side authorization, strict protocol validation, limits, fuzzing |
| Workspace secret leakage | Project folders often contain credentials and local configuration | Filter ignored/secret files, show share preview, require explicit approval |
| Scope explosion | IDEs can absorb years of features | Lock MVP boundary; defer Git, debugger, plugins, remote execution, and hosted infrastructure |

---

## 14. Definition of done for each subsystem

### Workspace

- Opens a folder and builds a stable tree.
- Honors ignore rules and hidden-file policy.
- Handles create/rename/delete safely.
- Detects external changes without losing dirty buffers.

### Document/editor

- One canonical buffer per document.
- Unicode-safe editing and correct offset conversion.
- Reliable undo/redo and save.
- No UI blocking during parse/save/network work.

### LSP

- Clean lifecycle and restart handling.
- Document versioning is correct.
- Diagnostics and core requests are mapped to the correct document version.

### Terminal

- Launches configured shell locally.
- Input/output/resize/exit all work.
- Bounded output and graceful shutdown.
- No remote terminal access by default.

### Collaboration

- Host can admit/revoke participants.
- Concurrent document edits converge.
- Presence/cursors are visible and ephemeral.
- Reconnect recovers missing updates.
- Every privileged message is authorized on the host.
- Workspace path and snapshot controls prevent unintended file access.

### Release

- Builds and installs reproducibly on supported platforms.
- Settings and workspace state survive restart.
- Logs are useful and redact secrets.
- User can understand session sharing and permissions.

---

## 15. What to implement first — exact starting order

If starting from an empty repository, follow this order rather than building the entire UI at once:

1. Create the Cargo workspace and CI checks.
2. Build a minimal Floem window and validate native input, clipboard, fonts, and scaling.
3. Create `k0-domain` and `k0-document` with Ropey; write Unicode and edit-operation tests before UI integration.
4. Build a single editor surface backed by the document engine.
5. Add file open/save and the workspace explorer.
6. Add Tree-sitter highlighting.
7. Add local terminal with portable-pty.
8. Add the LSP client and Rust language support.
9. Add Yrs to the document layer and prove convergence using two local processes.
10. Add host/join network transport, then permissions and reconnect behavior.
11. Add themes, packaging, polish, and release testing.

A tiny end-to-end vertical slice is more valuable than six disconnected screens. At the end of the first milestone, K0 should open one Rust file, render it, let the user type, highlight syntax, save it, and reopen it. Everything else grows from that reliable path.

---

## 16. Reference documentation

These references support the technology choices and should be rechecked when dependencies are selected or upgraded:

- [Floem crate documentation](https://docs.rs/floem/latest/floem/) — native cross-platform Rust GUI framework.
- [COSMIC Text repository](https://github.com/pop-os/cosmic-text) — pure-Rust text shaping, layout, and rendering; supports Windows, macOS, and Linux.
- [Ropey documentation](https://docs.rs/ropey/latest/ropey/) — UTF-8 text rope and Unicode-aware indexing.
- [Tree-sitter introduction](https://tree-sitter.github.io/tree-sitter/) and [Rust bindings](https://docs.rs/tree-sitter/latest/tree_sitter/) — incremental parsing and Rust integration.
- [Tokio tutorial](https://tokio.rs/tokio/tutorial) — asynchronous Rust runtime and networking building blocks.
- [Yrs documentation](https://docs.rs/yrs/latest/yrs/) and [Yrs repository](https://github.com/y-crdt/y-crdt) — Rust port of Yjs, shared documents, updates, and awareness/sync support.
- [portable-pty documentation](https://docs.rs/portable-pty/latest/portable_pty/) — cross-platform PTY abstraction.
- [async-lsp documentation](https://docs.rs/async-lsp/latest/async_lsp/) — asynchronous LSP framework that can model clients and servers.
- [LSP types documentation](https://docs.rs/lsp-types/latest/lsp_types/) — Rust types for the Language Server Protocol.
- [notify documentation](https://docs.rs/notify/latest/notify/) — cross-platform filesystem notifications.
- [rusqlite documentation](https://docs.rs/rusqlite/latest/rusqlite/) — SQLite wrapper for Rust.
- [NATS JetStream concepts](https://docs.nats.io/concepts/jetstream) — reference only for a possible later hosted messaging layer; not required for MVP.

---

## Final architecture recommendation

Build K0 as a **local-first Rust modular monolith** with a canonical document engine at its center. Use Floem as an isolated UI shell, Ropey for text storage, Tree-sitter for incremental syntax, an LSP client process manager for language intelligence, portable-pty for local terminals, Yrs for shared text and presence, WebSocket/TLS for host-relayed sessions, and SQLite for application metadata. Keep source files on the filesystem. Make collaboration opt-in and permissioned. Keep terminals private. Prove each difficult subsystem with a small technical spike before expanding the product surface.

**The central dependency is the document engine.** Once opening, editing, saving, undoing, parsing, and versioning a document are reliable, LSP and collaboration can attach to the same stream of document changes. That is the architectural decision that will keep K0 from becoming a collection of disconnected features.
