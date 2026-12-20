"""Stage the native examples' declared public headers and apply the consumer gate."""

from pathlib import Path
import shutil
import subprocess
import tomllib


STACK = Path(__file__).resolve().parents[2]


def install_headers(work, target, slots, roots):
    """Resolve both module layouts through the same public installation manifest."""
    layout = STACK / target / "folder-structures/composition_root.toml"
    spec = tomllib.loads(layout.read_text(encoding="utf-8"))
    language = target.split("-")[0]
    source = STACK / target / "code-structures" / language / "composition_root/umbrella.toml"
    doc = tomllib.loads(source.read_text(encoding="utf-8"))
    umbrella = work / spec["paths"]["umbrella_header"].format(**slots)
    public = work / target / "include"
    if umbrella.name != doc["metadata"]["file_name"] or umbrella.parent != public / slots["project"]:
        raise ValueError(f"Umbrella path and template disagree for {target}")
    umbrella.parent.mkdir(parents=True, exist_ok=True)
    with umbrella.open("x", encoding="utf-8") as stream:
        stream.write(doc["template"]["code"].format(**slots))
    for pattern in spec["install"]["module_headers"]:
        relative = Path(pattern.format(**slots))
        if (relative.parts[:1] != (slots["module"],) or ".." in relative.parts
                or relative.suffix != umbrella.suffix):
            raise ValueError(f"Invalid installed header for {target}: {relative}")
        layer = relative.parts[1]
        path = public / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        with (roots[layer] / relative).open("rb") as source_file, path.open("xb") as dest:
            shutil.copyfileobj(source_file, dest)

    # Check the rendered umbrella itself, in addition to the synthetic failing fixtures.
    subprocess.run(["git", "init", "-q"], cwd=work, check=True)
    subprocess.run(["git", "add", "--", umbrella.relative_to(work)], cwd=work, check=True)
    subprocess.run(["bash", STACK / "repo-scripts/check_module_files.sh"], cwd=work, check=True,
                   stdout=subprocess.PIPE, timeout=30)
    return public
