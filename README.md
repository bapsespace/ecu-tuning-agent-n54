<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/img/banner-dark.svg">
  <img alt="ECU Tuning Agent N54. Talk to an LLM about your logs. Fixed rules do the maths. You decide." src="docs/img/banner-light.svg" width="100%">
</picture>

<p align="center">
  <a href="https://github.com/bapsespace/ecu-tuning-agent-n54/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/bapsespace/ecu-tuning-agent-n54/actions/workflows/ci.yml/badge.svg"></a>
  <img alt="Status: experimental" src="https://img.shields.io/badge/status-experimental-c2521a">
  <img alt="MCP server, 17 tools" src="https://img.shields.io/badge/MCP-17_tools-1f6fcb">
  <a href="LICENSE"><img alt="Licence: GPL-3.0" src="https://img.shields.io/badge/licence-GPL--3.0-5f5f63"></a>
</p>

<p align="center"><b>An MCP server and local viewer for tuning the BMW N54 from its bin, a TunerPro XDF and MHD logs.</b></p>

> [!CAUTION]
> **Experimental. A wrong tune can destroy an engine.** It does not flash, and correct checksums don't make a tune safe.
> "No finding" does not mean the engine is healthy. [Read this before you use it](docs/REFERENCE.md#read-this-first).

## One round

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/img/loop-dark.svg">
  <img alt="Log, review, propose, approve, flash, then new logs show if it helped. You log, approve and flash; the rules review and propose." src="docs/img/loop-light.svg" width="100%">
</picture>

## Who does what

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/img/roles-dark.svg">
  <img alt="The LLM talks: asks, picks tools, explains. n54tune computes: fixed rules and hard limits. You decide: confirm, approve or reject, export and flash." src="docs/img/roles-light.svg" width="100%">
</picture>

## See every change before you say yes

Before, after and difference, with the evidence behind each cell:

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/img/viewer-table-dark.png">
  <img alt="The viewer: a timing table with one changed cell, 8.5 to 7 degrees, the evidence for it, and the table as a 3D surface" src="docs/img/viewer-table-light.png" width="100%">
</picture>

<details>
<summary><b>The pull behind it</b></summary>
<br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/img/viewer-pull-dark.png">
  <img alt="A full-throttle pull: knock correction per cylinder, load against request, engine speed" src="docs/img/viewer-pull-light.png" width="100%">
</picture>

</details>

<sub>Pictures of the real viewer with a made-up car. The numbers are not a tune.</sub>

## Get started

**Let Claude Code install it.** Paste this:

```
Read https://raw.githubusercontent.com/bapsespace/ecu-tuning-agent-n54/main/llms-install.md and install it for me, step by step.
```

**Or download it yourself:**

| Your computer | Download |
|---|---|
| **Windows** | [n54tune-windows-x86_64.zip](https://github.com/bapsespace/ecu-tuning-agent-n54/releases/latest/download/n54tune-windows-x86_64.zip) |
| **Mac** with Apple silicon (M1 or newer) | [n54tune-macos-arm64.tar.gz](https://github.com/bapsespace/ecu-tuning-agent-n54/releases/latest/download/n54tune-macos-arm64.tar.gz) |
| **Mac** with an Intel processor | [n54tune-macos-x86_64.tar.gz](https://github.com/bapsespace/ecu-tuning-agent-n54/releases/latest/download/n54tune-macos-x86_64.tar.gz) |
| **Linux** | [n54tune-linux-x86_64.tar.gz](https://github.com/bapsespace/ecu-tuning-agent-n54/releases/latest/download/n54tune-linux-x86_64.tar.gz) |

Where to put it, how to connect it and what to do if your system warns: [Install](docs/REFERENCE.md#install). Or [build it yourself](docs/REFERENCE.md#build-it-yourself).

Then start Claude Code and type **`/n54tune`**. Have ready: the bin that is in the car now, an XDF that fits it, and MHD logs. **No bin or XDF?** One MHD log is enough to start: the program finds your ECU version and downloads the matching files. That way is only for cars with the original turbos, injectors and boost sensor. Never let an LLM run `n54tune approve`, `export` or `--override-limits`.

## Read more

| | |
|---|---|
| [User guide](docs/USER_GUIDE.md) | one full round, step by step |
| [Reference](docs/REFERENCE.md) | everything: tools, commands, where your data goes, limits |
| [Rules](docs/RULES.md) | every number and where it comes from |
| [Design](docs/DESIGN.md) · [Status](docs/STATUS.md) · [Roadmap](docs/ROADMAP.md) | how it is built, what is done, what comes next |
| [Install](llms-install.md) · [Guide](docs/LLM_GUIDE.md) for LLMs | give these to your agent |

---

<sub>The XDFs and base bins it downloads come from [dmacpro91/BMW-XDFs](https://github.com/dmacpro91/BMW-XDFs). They are not part of this project.</sub>

<sub>GPL-3.0-only, without any warranty. Not affiliated with BMW, MHD or TunerPro.</sub>
