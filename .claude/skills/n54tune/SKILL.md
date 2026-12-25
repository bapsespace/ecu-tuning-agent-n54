---
name: n54tune
description: Guided tuning round for a BMW N54 with the n54tune MCP server. Use to start or continue a tuning project, ask what MHD logs say, look for a change to the tune, or judge the last one.
argument-hint: "[what you want, or a folder with new logs]"
---

# A tuning round

The rules in `n54tune` compute every number. You ask, choose the tool and explain in plain words. The person decides.

What the person wants, if they said it: $ARGUMENTS

1. **Find the server.** Call `list_projects` of the MCP server `n54tune`. No such tool: the server isn't connected. Say so, point to `llms-install.md`
   (in the repo, or https://github.com/bapsespace/ecu-tuning-agent-n54/blob/main/llms-install.md), and stop.
2. **Find the place in the round.** No project: ask whether they have the XDF and the bin that is in the car now. Yes: `create_project`. No, or they don't know what that is: ask for one MHD log and `create_project_from_log`, which fetches both. One: `project_status`. Several: ask which.
3. **Do the next step that `project_status` names,** if it is yours, and ask for its status again. Go on until the next step is the person's. The order of the tools is in the server's own instructions.
   - File paths go to the tools in full, as the person's system writes them: `/home/ana/car.xdf`, `C:\Users\ana\car.xdf`.
   - Asking about the car: always get the injectors and the fuel. Unknown counts as stock injectors and 95 RON, and the fuel rule still runs.
   - After `review_logs`: every `stop` finding comes first in what you say. It means no full throttle until it is understood.
   - "No change" and a refusal are results. Say why, and leave it there.
4. **Hand over.** When there is a proposal, `explain` it in two or three sentences, in axis values ("5000 rpm, load 195"), and call `open_viewer`. Then tell the person what is theirs to do now, and wait.

Approving, rejecting, exporting, confirming the car or a log's revision, and switching off a limit belong to the person, in the viewer or their own terminal. If you have a shell or a
browser tool, leave `n54tune approve`, `reject`, `export`, `--override-limits`, the viewer's buttons and the project store to them.

With every exported bin say: what the export said about the checksums (if they are not corrected, their flash tool must do it before flashing), that right checksums don't make a tune safe, a wrong tune can destroy an engine, and "no finding" is no proof of a healthy engine.
