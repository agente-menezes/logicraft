"""Build the GitHub Pages files and copy screenshots from a public release."""
import argparse
import shutil
from pathlib import Path
import subprocess
from string import Template


ROOT = Path(__file__).resolve().parent
GITHUB = "https://github.com/hugoferreira/logicraft"
PAGES = (
    ("index.html", "Overview", "Logicraft · A circuit workbench"),
    ("learn.html", "Circuit labs", "Circuit labs · Logicraft"),
    ("investigate.html", "Solver comparison", "Solver comparison · Logicraft"),
    ("start.html", "Run Logicraft", "Run Logicraft · Logicraft"),
    ("reference.html", "Reference", "Reference · Logicraft"),
)
SCREENSHOTS = (
    "half-adder.png", "rc-filter.png", "mos-6502.png", "1n4148-diode.png",
    "circuitjs-ringing.png", "vga-crt-ghosting.png",
)


def build(destination: Path, screenshot_ref: str):
    describe_tag = ["git", "describe", "--tags", "--exact-match", "--match", "v[0-9]*"]
    tagged_screenshots = subprocess.run(
        [*describe_tag, screenshot_ref], cwd=ROOT, capture_output=True, text=True
    )
    tag = tagged_screenshots.stdout.strip() or subprocess.check_output(
        [*describe_tag, "release"], cwd=ROOT, text=True
    ).strip()
    destination.mkdir(parents=True, exist_ok=True)
    layout = Template((ROOT / "layout.html").read_text())
    for filename, _, title in PAGES:
        nav = []
        for href, text, _ in PAGES:
            current = ' aria-current="page"' if href == filename else ""
            nav.append(f'<a href="{href}"{current}>{text}</a>')
        body = (
            (ROOT / filename).read_text()
            .replace("@GITHUB@", GITHUB)
            .replace("@RELEASE_TAG@", tag)
        )
        page = layout.substitute(
            title=title, nav="".join(nav), body=body, github=GITHUB, release_tag=tag
        )
        (destination / filename).write_text(page)
    for filename in ("site.css", "icon.svg"):
        (destination / filename).write_bytes((ROOT / filename).read_bytes())

    assets = destination / "assets"
    assets.mkdir(exist_ok=True)
    for filename in SCREENSHOTS:
        data = subprocess.check_output(
            ["git", "show", f"{screenshot_ref}:docs/screenshots/{filename}"],
            cwd=ROOT,
        )
        (assets / filename).write_bytes(data)
    shutil.copytree(ROOT / "evidence", destination / "evidence", dirs_exist_ok=True)
    (destination / ".nojekyll").touch()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--screenshot-ref", default="release")
    args = parser.parse_args()
    build(args.destination, args.screenshot_ref)
