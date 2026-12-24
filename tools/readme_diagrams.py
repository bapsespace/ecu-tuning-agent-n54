"""Draws the README's diagrams as SVG, light and dark: python3 tools/readme_diagrams.py docs/img"""
import sys
from pathlib import Path

THEMES = {
    "light": dict(bg="#f7f7f8", card="#ffffff", ink="#191919", ink2="#5f5f63", line="#d6d6db", blue="#1f6fcb", soft="#eaf2fc", orange="#c2521a", osoft="#fdf0e8", green="#0b7a3b", gsoft="#e9f7ea"),
    "dark": dict(bg="#15171b", card="#1e2126", ink="#efefef", ink2="#a8a8ae", line="#3a3d44", blue="#6aabf1", soft="#17273a", orange="#f59a68", osoft="#38241a", green="#6ccf8f", gsoft="#16301f"),
}
FONT = "system-ui,-apple-system,'Segoe UI',Roboto,'Noto Sans',sans-serif"


def text(x, y, s, fill, size=18, weight=400, anchor="start"):
    return f'<text x="{x}" y="{y}" fill="{fill}" font-size="{size}" font-weight="{weight}" text-anchor="{anchor}">{s}</text>'


def box(x, y, w, h, fill, stroke, r=16):
    return f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{r}" fill="{fill}" stroke="{stroke}" stroke-width="1.5"/>'


def arrow(d, colour):
    return f'<path d="{d}" fill="none" stroke="{colour}" stroke-width="2.5" stroke-linecap="round" marker-end="url(#a)"/>'


def page(w, h, title, body, t):
    marker = f'<defs><marker id="a" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse"><path d="M0 0 10 5 0 10z" fill="{t["ink2"]}"/></marker></defs>'
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" font-family="{FONT}" role="img"><title>{title}</title>{marker}{body}</svg>\n'


def banner(t):
    b = box(1, 1, 1198, 278, t["bg"], t["line"], 24)
    b += f'<rect x="64" y="64" width="64" height="64" rx="14" fill="#257de0"/><path d="M76 110 90 92l10 10 16-22" fill="none" stroke="#fff" stroke-width="6" stroke-linecap="round" stroke-linejoin="round"/>'
    b += text(152, 111, "ECU Tuning Agent N54", t["ink"], 44, 700)
    b += text(64, 178, "Talk to an LLM about your logs.", t["ink"], 24) + text(64, 212, "Fixed rules do the maths. You decide.", t["ink2"], 24)
    # a tuning table with one changed cell
    for r in range(6):
        for c in range(9):
            hit = (r, c) == (3, 6)
            shade = 0.12 + 0.075 * (8 - c) + 0.03 * r
            x, y = 772 + c * 42, 46 + r * 32
            b += f'<rect x="{x}" y="{y}" width="38" height="28" rx="5" fill="{t["blue"]}" fill-opacity="{shade:.2f}"/>'
            if hit:
                b += f'<rect x="{x}" y="{y}" width="38" height="28" rx="5" fill="none" stroke="{t["orange"]}" stroke-width="4"/>'
    return page(1200, 280, "ECU Tuning Agent N54: talk to an LLM about your logs, fixed rules do the maths, you decide", b, t)


def loop(t):
    steps = [
        ("Log", "Drive and record", "with MHD", "you"), ("Review", "Knock, lean, fuel", "pressure, boost", "code"),
        ("Propose", "One small change,", "within hard limits", "code"), ("Approve", "Look at it in the", "viewer, yes or no", "you"),
        ("Flash", "Checksum and flash", "with your own tool", "you"),
    ]
    who = {"you": (t["orange"], t["osoft"], "YOU"), "code": (t["blue"], t["soft"], "RULES")}
    b = box(1, 1, 1198, 298, t["bg"], t["line"], 24)
    for i, (name, a, c, w) in enumerate(steps):
        x = 36 + i * 230
        colour, soft, label = who[w]
        b += box(x, 44, 200, 158, t["card"], t["line"])
        b += f'<rect x="{x + 18}" y="62" width="{64 if w == "code" else 48}" height="24" rx="12" fill="{soft}"/>' + text(x + 18 + (32 if w == "code" else 24), 79, label, colour, 13, 700, "middle")
        b += text(x + 18, 122, f"{i + 1}. {name}", t["ink"], 23, 700) + text(x + 18, 154, a, t["ink2"], 17) + text(x + 18, 178, c, t["ink2"], 17)
        if i < 4:
            b += arrow(f"M{x + 204} 123H{x + 224}", t["ink2"])
    b += arrow("M1056 206V232Q1056 250 1038 250H154Q136 250 136 232V210", t["ink2"])
    b += f'<rect x="452" y="234" width="296" height="32" fill="{t["bg"]}"/>' + text(600, 256, "New logs show if it helped", t["ink"], 18, 600, "middle")
    return page(1200, 300, "One round: log, review, propose, approve, flash, and again with new logs", b, t)


def roles(t):
    cards = [
        ("The LLM", "talks", ["Asks about your car", "Picks the tools", "Explains every change"], "Can't write a table value", t["blue"], t["soft"]),
        ("n54tune", "computes", ["Reads bin, XDF and logs", "Fixed rules, in Rust", "Hard limits, checked twice"], "Never changes your files", t["green"], t["gsoft"]),
        ("You", "decide", ["Confirm car and logs", "Approve or reject", "Export, then flash"], "No MCP tool can approve", t["orange"], t["osoft"]),
    ]
    links = ["MCP", "Viewer"]
    b = box(1, 1, 1198, 338, t["bg"], t["line"], 24)
    for i, (name, verb, lines, foot, colour, soft) in enumerate(cards):
        x = 36 + i * 404
        b += box(x, 40, 320, 260, t["card"], t["line"]) + f'<rect x="{x}" y="40" width="320" height="6" rx="3" fill="{colour}"/>'
        b += f'<text x="{x + 24}" y="92" font-size="26" font-weight="700" fill="{t["ink"]}">{name} <tspan fill="{colour}">{verb}</tspan></text>'
        for j, line in enumerate(lines):
            y = 134 + j * 32
            b += f'<circle cx="{x + 30}" cy="{y - 6}" r="4" fill="{colour}"/>' + text(x + 46, y, line, t["ink2"], 19)
        b += f'<rect x="{x + 20}" y="240" width="280" height="40" rx="10" fill="{soft}"/>' + text(x + 160, 266, foot, colour, 17, 600, "middle")
        if i < 2:
            b += f'<path d="M{x + 330} 170H{x + 394}" stroke="{t["ink2"]}" stroke-width="2.5" marker-start="url(#a)" marker-end="url(#a)"/>' + text(x + 362, 154, links[i], t["ink2"], 16, 600, "middle")
    return page(1200, 340, "The LLM talks, n54tune computes, you decide", b, t)


out = Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)
for theme, t in THEMES.items():
    for draw in (banner, loop, roles):
        (out / f"{draw.__name__}-{theme}.svg").write_text(draw(t))
