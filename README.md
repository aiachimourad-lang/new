# Nawa

Nawa is a web browser built on its own fork of the Servo engine (Rust), with an Edge-style interface.

- `overlay/`: Nawa's interface and branding, copied over Servo's `ports/servoshell` and `resources`.
- `patches/apply.py`: Nawa's engine fixes on top of Servo.
- `.github/workflows/build-windows.yml`: builds the Windows release on every push.
