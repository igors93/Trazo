#!/usr/bin/env python3
"""Independent IFC2x3 / IFC4 / IFC4.3 schema & geometry validator for Trazo CI (T-44).

Validates every `.ifc` file in the given directory using IfcOpenShell:
1. Full EXPRESS schema and rule validation (`ifcopenshell.validate.validate(..., express_rules=True)`).
2. Real 3D B-Rep geometry creation (`ifcopenshell.geom.create_shape`) on every represented product.
"""

from __future__ import annotations

import pathlib
import sys

import ifcopenshell
import ifcopenshell.geom
import ifcopenshell.validate


def validate_file(path: pathlib.Path) -> list[str]:
    errors: list[str] = []
    model = ifcopenshell.open(str(path))
    logger = ifcopenshell.validate.json_logger()
    ifcopenshell.validate.validate(model, logger, express_rules=True)
    for entry in logger.statements:
        level = str(entry.get("level", "")).lower()
        if level in ("error", "critical") or "error" in level:
            errors.append(f"[SCHEMA] {path.name}: {entry.get('message')} ({entry.get('instance')})")

    settings = ifcopenshell.geom.settings()
    represented = 0
    geom_ok = 0
    for product in model.by_type("IfcProduct"):
        if product.Representation is None:
            continue
        if product.is_a("IfcOpeningElement"):
            continue
        represented += 1
        try:
            shape = ifcopenshell.geom.create_shape(settings, product)
            if len(shape.geometry.verts) == 0:
                errors.append(
                    f"[GEOM] {path.name}: {product.is_a()} #{product.id()} produced empty mesh"
                )
            else:
                geom_ok += 1
        except Exception as exc:  # noqa: BLE001
            errors.append(f"[GEOM] {path.name}: {product.is_a()} #{product.id()} failed: {exc}")

    print(
        f"Validated {path.name} ({model.schema}): "
        f"{represented} represented products, {geom_ok} meshes OK, {len(errors)} error(s)"
    )
    return errors


def main(argv: list[str]) -> int:
    if len(argv) < 2:
        print("Usage: validate_ifc.py <directory-with-ifc-files>", file=sys.stderr)
        return 2
    target = pathlib.Path(argv[1])
    files = sorted(target.glob("*.ifc"))
    if not files:
        print(f"No .ifc files found in {target}", file=sys.stderr)
        return 2

    all_errors: list[str] = []
    for ifc_file in files:
        all_errors.extend(validate_file(ifc_file))

    if all_errors:
        print("\nIFC validation failures:", file=sys.stderr)
        for err in all_errors[:50]:
            print(f"  - {err}", file=sys.stderr)
        if len(all_errors) > 50:
            print(f"  ... and {len(all_errors) - 50} more.", file=sys.stderr)
        return 1

    print(f"All {len(files)} IFC files passed EXPRESS + 3D geometry validation.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
