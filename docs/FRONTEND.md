# Front end (`crates/zinfinite`)

Terminal client, per-user owner process and web server around `zi_engine::session::spawn`.
The contract with the engine is `crates/zi-engine/src/ui.rs`.

## Structure
- `cli.rs`: subcommands (add `play`, `check`, `costs`, `images` here).
- `screen/`: `model` (shared screen), `view` (one client's size, scroll, `[MORE]`, drawing),
  `wrap`, `editor`, `input` (keys; xterm byte parser), `paint` (buffer to ANSI), `theme`, `text`.
- `owner/`: `hub` (the only task that changes state), `serve` (socket, signals), `spawn`
  (start a detached owner), `runtime` (directory, flock, peer uid), `proto`.
- `client.rs`: raw mode; sends keys, writes bytes.
- `web/`: `mod` (routes), `socket` (WebSocket client), `auth`, `assets/`.
  Vendored: @xterm/xterm 6.0.0 and @xterm/addon-fit 0.11.0 (`LICENSE.*` beside them).

## Windows
There is no Unix socket, no background owner and no `exec`. `owner::serve::start` runs engine, hub and web server inside the
one program (`cli::background` has both versions), and the terminal is a client over an in-memory pipe, exactly as with
`--direct`. A lock file keeps two windows off the same saves. Whatever else differs between systems is in
`zi-engine/src/machine.rs`.

## Protocol (Unix socket)
Packet: `u32` big-endian length, kind byte, payload. Kind 0 is JSON (`ClientMsg`/`OwnerMsg`),
kind 1 terminal bytes. A terminal sends `Hello` then `Input`/`Resize`; `web start` and `stop`
send one `Control` and get one `Reply`. Bump `PROTOCOL_VERSION` on incompatible change.
WebSocket: binary frames are terminal bytes. JSON out: `theme`, `picture {id,caption}`, `bye`.
JSON in: `resize {cols,rows}` (first), `data {d}`, `wheel {up}`.

## Invariants
- Terminals and browsers are drawn by the same `View::render` + `Painter`. Never add a second path.
- The hub never blocks: `try_send` to the engine and to clients. A client with a full queue
  misses the frame and is fully repainted later.
- All engine text goes through `sanitize` (in `Screen::apply`) before it is stored.
- One input line, shared. Scroll, `[MORE]` and notices are per client.
- `UiEvent::Quit` names no client: the hub closes whoever last sent `/quit`, `quit` or `q`,
  else whoever sent the last line.
- Colours: `theme::role` says how each kind of text looks. Only the `color` theme uses more than ink and paper; speech is
  found by its quotation marks when drawing (`wrap::speech`), never marked in the stored text.
- `[MORE]` counts from the last `Echo` block (or `Clear`).
- Pictures: only the current one, by random id, and only if its bytes are PNG, JPEG or WebP.
- Web refuses to start without a password; POST and WebSocket require a matching `Origin`
  (the `Host`, or `web.public_origin`). Sessions live in memory: restart after a password change.
- The owner exits after 10 idle minutes (no clients, no web): `Cmd::Shutdown`, then wait.

## Testing
    cargo test -p zinfinite
    cargo clippy -p zinfinite --all-targets -- -D warnings
`tests/screen.rs` snapshots, `hub.rs` several clients, `web.rs` mirroring and refusals,
`e2e.rs` the real binary in ptys (Linux and macOS). For manual runs point `ZINFINITE_RUNTIME_DIR`,
`ZINFINITE_DATA` and `ZINFINITE_CONFIG` at temporary directories, and finish with
`zinfinite stop`. `ZINFINITE_IDLE_SECS` shortens the idle exit. Owner errors: `<data>/owner.log`.
