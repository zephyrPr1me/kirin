# KIRIN

KIRIN is a single-window terminal download manager for [aria2c](https://aria2.github.io/) and [Hydra](https://github.com/ghostery/hydra) (the download manager, not THC-Hydra). It is written in Rust with [ratatui](https://ratatui.rs/).

## Features

- Manage a download queue from one dashboard: add URLs, pause, resume, retry, cancel, and remove jobs.
- Drive either aria2c (over a private local JSON-RPC daemon) or Hydra as the download engine.
- Choose between presets: Smart, Turbo, Large File, Gentle, Compatibility, and Custom.
- Switch engines, change the destination directory, inspect logs, and view statistics in-app.
- Persists configuration, queue history, and logs across sessions.

## Requirements

- Rust 1.85 or newer.
- At least one supported engine available on `PATH` (or configured by path):
  - `aria2c`
  - Hydra Download Manager (`hya`, to avoid clashing with THC-Hydra's `hydra`)

## Build and run

```sh
cargo run --release
```

## Key bindings

| Key | Action |
| --- | --- |
| `N` | Focus the URL field |
| `Enter` | Add a URL or open the selected job's actions |
| `Tab` | Switch between the URL field and queue |
| `Up` / `Down` | Move through the queue |
| `Space` | Pause or resume the selected download |
| `C` | Cancel the selected download |
| `R` | Retry a failed or cancelled download |
| `X` / `Delete` | Remove the selected entry |
| `P` | Choose a preset |
| `B` | Choose a backend engine |
| `D` | Change the destination directory |
| `Y` | Edit the Custom preset |
| `F` | Clear finished jobs |
| `L` | Open the logs overlay |
| `H` / `?` | Show help |
| `Q` / `Ctrl+C` | Save state and quit |

## Configuration and state

- Configuration: `~/.config/kirin/config.toml`
- Queue history and state: `~/.local/share/kirin/state.json`
- Logs: `~/.local/state/kirin/kirin.log`

## Tests

```sh
cargo test
```

## License

MIT. See [LICENSE](LICENSE).
