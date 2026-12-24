# Install n54tune (for an LLM)

You are installing `n54tune`, an MCP server and viewer for tuning a BMW N54, on a person's computer. Run the steps in order, and show each command before it changes something. Used on Linux only so far; on macOS or Windows say that it is untried.

1. **Tell the person first:** it is experimental, no bin made by it has been flashed or driven, its limits come from one modified car, and a wrong tune can destroy an engine. What the tools answer (table and log values, file names, the car's parts) goes to the LLM provider. Go on when they say yes.
2. **Rust.** `cargo --version` must work. If not, ask the person to install stable Rust from https://rustup.rs.
3. **Get it and build it,** in a folder the person chooses:
   ```
   git clone https://github.com/bapsespace/ecu-tuning-agent-n54
   cd ecu-tuning-agent-n54
   cargo build --release --locked
   ```
   Done when `target/release/n54tune --help` prints the commands.
4. **Connect it.** Ask which one they want.
   - *Claude Code, in this folder only:* nothing to do. `.mcp.json` and the skill are in the repo. The person starts `claude` in its top folder and allows the server when asked.
   - *Claude Code, in every folder:* from the top folder of the repo,
     ```
     claude mcp add --scope user n54tune -- "$PWD/target/release/n54tune" mcp
     mkdir -p ~/.claude/skills && ln -s "$PWD/.claude/skills/n54tune" ~/.claude/skills/n54tune
     ```
   - *Claude Desktop (untried):* Settings, Developer, Edit Config. Add this beside the servers already there, with the real path, and restart it:
     ```json
     { "mcpServers": { "n54tune": { "command": "/full/path/to/ecu-tuning-agent-n54/target/release/n54tune", "args": ["mcp"] } } }
     ```
   - *Another MCP client (untried):* a stdio server, command `n54tune`, argument `mcp`.
5. **Check it.** In Claude Code, `claude mcp list` shows `n54tune` as connected; in the repo folder it says "pending approval" until the person has allowed it. In a new session `/n54tune` is in the list of commands.
6. **Hand over.** The person starts with `/n54tune`, and needs: the bin that is in the car now, an XDF that fits it, and MHD logs (CSV). Those files stay out of git, issues and pull requests.

Using it: [docs/LLM_GUIDE.md](docs/LLM_GUIDE.md). Everything else: [docs/REFERENCE.md](docs/REFERENCE.md).
