# Install n54tune (for an LLM)

You are installing `n54tune`, an MCP server and viewer for tuning a BMW N54, on a person's computer. It runs on Windows, macOS and Linux. Run the steps in order, and show each command before it changes something. Nothing here needs administrator rights.

## 1. Tell the person first

It is experimental, and a wrong tune can destroy an engine. What the tools answer (table and log values, file names, the car's parts) goes to the LLM provider. Go on when they say yes.

## 2. Find the right download

| System | How to tell | File |
|---|---|---|
| Windows | `$env:PROCESSOR_ARCHITECTURE` in PowerShell says `AMD64`, or `ARM64` on Windows 11 | `n54tune-windows-x86_64.zip` |
| macOS, Apple silicon | `sysctl -n hw.optional.arm64` says `1` | `n54tune-macos-arm64.tar.gz` |
| macOS, Intel | the same command says `0` or gives an error | `n54tune-macos-x86_64.tar.gz` |
| Linux | `uname -m` says `x86_64` | `n54tune-linux-x86_64.tar.gz` |

Anything else, or the download isn't there (error 404): [build it from source](#build-from-source). In WSL, follow Linux.

## 3. Download, check, install

Run the whole block for the system. It downloads into a new temporary folder and compares the checksum before it unpacks anything. Then it puts the program and the skill `/n54tune` in place.

**If it says STOP, stop.** The file is not the one that was published. Delete it, tell the person, and don't unpack or run it. You may run the block once more, in case the download broke off.

The same block also updates an older version: it replaces the program and the skill, and leaves the projects alone. Restart Claude afterwards.

### Linux

```bash
(
set -eu
file=n54tune-linux-x86_64.tar.gz
from=https://github.com/bapsespace/ecu-tuning-agent-n54/releases/latest/download
cd "$(mktemp -d)"
curl -fsSLO "$from/$file"
curl -fsSLO "$from/SHA256SUMS.txt"
want=$(awk -v f="$file" '$2 == f || $2 == "*" f { print $1 }' SHA256SUMS.txt)
have=$(sha256sum "$file" | cut -d ' ' -f 1)
if [ -z "$want" ] || [ "$want" != "$have" ]; then
  echo "STOP: the checksum of $PWD/$file is wrong"
  exit 1
fi
mkdir unpacked
tar -xzf "$file" -C unpacked
mkdir -p "$HOME/.local/bin"
cp unpacked/n54tune "$HOME/.local/bin/n54tune.new"
chmod 755 "$HOME/.local/bin/n54tune.new"
mv -f "$HOME/.local/bin/n54tune.new" "$HOME/.local/bin/n54tune"
if [ -L "$HOME/.claude/skills/n54tune" ]; then rm "$HOME/.claude/skills/n54tune"; fi
mkdir -p "$HOME/.claude/skills/n54tune"
cp unpacked/skills/n54tune/SKILL.md "$HOME/.claude/skills/n54tune/SKILL.md"
"$HOME/.local/bin/n54tune" --version
)
```

### macOS

```bash
(
set -eu
if [ "$(sysctl -n hw.optional.arm64 2>/dev/null)" = 1 ]; then
  file=n54tune-macos-arm64.tar.gz
else
  file=n54tune-macos-x86_64.tar.gz
fi
from=https://github.com/bapsespace/ecu-tuning-agent-n54/releases/latest/download
cd "$(mktemp -d)"
curl -fsSLO "$from/$file"
curl -fsSLO "$from/SHA256SUMS.txt"
want=$(awk -v f="$file" '$2 == f || $2 == "*" f { print $1 }' SHA256SUMS.txt)
have=$(shasum -a 256 "$file" | cut -d ' ' -f 1)
if [ -z "$want" ] || [ "$want" != "$have" ]; then
  echo "STOP: the checksum of $PWD/$file is wrong"
  exit 1
fi
mkdir unpacked
tar -xzf "$file" -C unpacked
mkdir -p "$HOME/.local/bin"
cp unpacked/n54tune "$HOME/.local/bin/n54tune.new"
chmod 755 "$HOME/.local/bin/n54tune.new"
mv -f "$HOME/.local/bin/n54tune.new" "$HOME/.local/bin/n54tune"
if [ -L "$HOME/.claude/skills/n54tune" ]; then rm "$HOME/.claude/skills/n54tune"; fi
mkdir -p "$HOME/.claude/skills/n54tune"
cp unpacked/skills/n54tune/SKILL.md "$HOME/.claude/skills/n54tune/SKILL.md"
"$HOME/.local/bin/n54tune" --version
)
```

### Windows

This is PowerShell, not Bash and not the Command Prompt. It works in the Windows PowerShell 5.1 that comes with Windows. If you have no PowerShell tool, ask the person to open PowerShell from the Start menu and paste the block there.

```powershell
& {
  $ErrorActionPreference = 'Stop'
  $ProgressPreference = 'SilentlyContinue'
  [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
  $file = 'n54tune-windows-x86_64.zip'
  $from = 'https://github.com/bapsespace/ecu-tuning-agent-n54/releases/latest/download'
  $dir = Join-Path $env:TEMP ('n54tune-' + [guid]::NewGuid())
  New-Item -ItemType Directory -Path $dir | Out-Null
  Invoke-WebRequest -UseBasicParsing -Uri "$from/$file" -OutFile "$dir\$file"
  Invoke-WebRequest -UseBasicParsing -Uri "$from/SHA256SUMS.txt" -OutFile "$dir\SHA256SUMS.txt"
  $want = ''
  foreach ($line in Get-Content "$dir\SHA256SUMS.txt") {
    $part = $line.Trim() -split '\s+\*?', 2
    if ($part[1] -eq $file) { $want = $part[0] }
  }
  $have = (Get-FileHash "$dir\$file" -Algorithm SHA256).Hash
  if (-not $want -or $want -ne $have) { throw "STOP: the checksum of $dir\$file is wrong" }
  Expand-Archive -Path "$dir\$file" -DestinationPath "$dir\unpacked"
  $bin = "$env:USERPROFILE\.local\bin"
  New-Item -ItemType Directory -Force -Path $bin | Out-Null
  Get-ChildItem $bin -Filter 'n54tune-old-*.exe' | Remove-Item -ErrorAction SilentlyContinue
  if (Test-Path "$bin\n54tune.exe") {
    Rename-Item "$bin\n54tune.exe" ('n54tune-old-' + [guid]::NewGuid() + '.exe')
  }
  Copy-Item "$dir\unpacked\n54tune.exe" "$bin\n54tune.exe"
  $skill = "$env:USERPROFILE\.claude\skills\n54tune"
  New-Item -ItemType Directory -Force -Path $skill | Out-Null
  Copy-Item "$dir\unpacked\skills\n54tune\SKILL.md" "$skill\SKILL.md" -Force
  & "$bin\n54tune.exe" --version
}
```

On an update the old program is renamed first, because Windows does not replace a program that is running. The next update deletes it.

### If the system warns or blocks it

The programs for Windows and macOS are not signed, so SmartScreen or Gatekeeper may warn. **That decision belongs to the person.** Tell them what the system says, and point them to [the steps for this one file](docs/REFERENCE.md#if-windows-or-macos-warns). Don't click it away for them, don't remove the mark from the file, and never turn off SmartScreen, Smart App Control, Gatekeeper or an antivirus.

## 4. Connect it

Ask which one they want.

**Claude Code,** in every folder. If an older entry exists, `claude mcp add` says so. If that entry has another path, remove it first with `claude mcp remove --scope user n54tune`.

Linux and macOS:

```bash
claude mcp add --scope user n54tune -- "$HOME/.local/bin/n54tune" mcp
```

Windows, in PowerShell (the quotes around `--` keep PowerShell from swallowing it):

```powershell
claude mcp add --scope user n54tune '--' "$env:USERPROFILE\.local\bin\n54tune.exe" mcp
```

**Claude Desktop.** Settings, Developer, Edit Config. Add this beside the servers already there, with the real full path, and restart it. `~`, `$HOME` and `%USERPROFILE%` don't work here.

```json
{ "mcpServers": { "n54tune": { "command": "/full/path/to/n54tune", "args": ["mcp"] } } }
```

On Windows write every backslash twice: `"C:\\Users\\NAME\\.local\\bin\\n54tune.exe"`.

**Another MCP client.** A stdio server: the full path of the program, argument `mcp`.

## 5. Check it

In Claude Code, `claude mcp list` shows `n54tune` as connected. In a new session `/n54tune` is in the list of commands.

## 6. Hand over

The person starts a new session and types `/n54tune`. They need: the bin that is in the car now, an XDF that fits it, and MHD logs (CSV). With only one MHD log, `/n54tune` can fetch the other two. Those files stay out of git, issues and pull requests.

Leave `n54tune approve`, `reject`, `export` and `--override-limits` to the person.

## Build from source

For any other system, or for a person who wants to build it. It needs git, stable Rust (`cargo --version` must work) and the system's build tools: see [Build it yourself](docs/REFERENCE.md#build-it-yourself). Ask the person to install what is missing. Then, in a folder they choose, one line at a time:

```
git clone https://github.com/bapsespace/ecu-tuning-agent-n54
cd ecu-tuning-agent-n54
cargo build --release --locked
```

Done when `target/release/n54tune --help` prints the commands (Windows: `.\target\release\n54tune.exe --help`). Then copy the program and `.claude/skills/n54tune/SKILL.md` to the places used in step 3, and go on with step 4.

Using it: [docs/LLM_GUIDE.md](docs/LLM_GUIDE.md). Everything else: [docs/REFERENCE.md](docs/REFERENCE.md).
