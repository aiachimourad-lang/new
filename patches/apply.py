# Nawa engine patches on top of Servo v0.9.0. Run from the servo/ checkout.
import pathlib, sys
fixes = [
    # servo#49411: panic "assertion failed: parent_proxy.currently_active().is_some()"
    # when a page with a sandboxed/cross-origin iframe reloads. The function below it
    # already returns None in that case, so the assert is wrong.
    ("components/script/dom/window/windowproxy.rs",
     "            assert!(parent_proxy.currently_active().is_some());\n",
     "            // Nawa: assert removed (servo#49411); the call below handles a missing document.\n"),
]
for path, old, new in fixes:
    p = pathlib.Path(path); s = p.read_text(encoding="utf-8")
    if old not in s:
        sys.exit(f"patch target not found in {path}")
    p.write_text(s.replace(old, new, 1), encoding="utf-8")
    print("patched", path)
