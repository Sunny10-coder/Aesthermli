#!/usr/bin/env python3
"""Writes a deterministic CycloneDX 1.5 SBOM for the Cargo workspace.

Every package in `cargo metadata` (workspace members and third-party crates)
becomes a component with a `pkg:cargo/...` purl. Output is stable: components
are sorted, no timestamps, and the serial number is derived from the content, so
two builds of the same tree produce byte-identical files.

Usage: python3 scripts/sbom.py [--output dist/sbom.cdx.json]
"""

from __future__ import annotations

import argparse
import hashlib
import json
import subprocess
import sys
from pathlib import Path


def cargo_metadata() -> dict:
    out = subprocess.run(
        ["cargo", "metadata", "--format-version", "1"],
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    return json.loads(out)


def uuid_like(digest: bytes) -> str:
    """A UUID shaped like the RFC 4122 v4/v5 spelling, derived from `digest`."""
    d = bytearray(digest[:16])
    d[6] = (d[6] & 0x0F) | 0x40
    d[8] = (d[8] & 0x3F) | 0x80
    h = d.hex()
    return f"{h[0:8]}-{h[8:12]}-{h[12:16]}-{h[16:20]}-{h[20:32]}"


def build(meta: dict) -> dict:
    root = Path(meta["workspace_root"]).resolve()
    members = set(meta["workspace_members"])
    components = []
    for pkg in meta["packages"]:
        manifest = Path(pkg["manifest_path"]).resolve()
        is_member = pkg["id"] in members
        purl = f"pkg:cargo/{pkg['name']}@{pkg['version']}"
        component = {
            "type": "library",
            "bom-ref": purl,
            "name": pkg["name"],
            "version": pkg["version"],
            "purl": purl,
            "scope": "required",
        }
        if pkg.get("license"):
            component["licenses"] = [{"license": {"id": pkg["license"]}}]
        if pkg.get("source"):
            component["externalReferences"] = [
                {"type": "vcs", "url": pkg["source"]}
            ]
        if is_member:
            component["group"] = "aether-os"
            component["properties"] = [
                {"name": "aether:workspace", "value": "true"},
                {"name": "aether:manifest", "value": str(manifest.relative_to(root))},
            ]
        components.append(component)
    components.sort(key=lambda c: c["bom-ref"])
    serial_source = json.dumps(components, sort_keys=True).encode()
    return {
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "serialNumber": f"urn:uuid:{uuid_like(hashlib.sha256(serial_source).digest())}",
        "version": 1,
        "metadata": {
            "tools": {"components": [{"type": "application", "name": "aether-sbom"}]},
            "component": {
                "type": "application",
                "bom-ref": "pkg:cargo/aether-shell",
                "name": "AETHER OS",
                "purl": "pkg:cargo/aether-shell",
            },
        },
        "components": components,
    }


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", default="dist/sbom.cdx.json")
    args = parser.parse_args()

    bom = build(cargo_metadata())
    out = Path(args.output)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(bom, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(f"{out}: {len(bom['components'])} components")
    return 0


if __name__ == "__main__":
    sys.exit(main())
