# Roadmap

The goal: someone who knows nothing about tuning can go from an unknown N54 to a careful, checked tune, led by an LLM. One piece at a time; each is tried on a real car before the next one builds on it.

| # | Piece | State |
|---|---|---|
| 1 | **Start from one MHD log.** The server finds the ECU version and fetches the matching XDF and base bin | built |
| 2 | **Plain words.** Every question and answer understandable without tuning knowledge | todo |
| 3 | **The app reads.** An Android app finds the ECU version and records the logs the rules need, and the server gets them without copying files | todo |
| 4 | **The app flashes.** Last, because a failed flash can leave the car dead | todo |

## Decided
- **Ready-made downloads for Windows, macOS and Linux,** so that nobody needs Rust to use it.
- **The app is a project and a repo of its own,** so that it can go into an app store later. This repo recommends it for better results and works without it.
- **MHD stays fully supported.** It is the way without the app, and for now the only one for iPhone users: the app is Android only.
- **The starting files are fetched, not shipped.** Their repo ([dmacpro91/BMW-XDFs](https://github.com/dmacpro91/BMW-XDFs)) has no licence, and the bins hold BMW's software.
- **Rules every piece keeps:** the LLM never approves, and it never starts a flash. A person does both.

## Open, before piece 4
- How a flash is started: which confirmation, on the phone, showing what.
- What must be true first: battery voltage, a full backup read from the car, the right ECU version, a correct checksum, and a tested way back after an interrupted flash.
- Tried on a bench ECU before any car.
