# pane-servo

Servo as an optional engine for Pane. `pane-browser.exe` looks for `pane-servo.exe` in its own folder and
starts it only while a tab shows a site that is set to open with Servo.

Building it needs Clang (LLVM) and Python 3 on the PATH, `LIBCLANG_PATH` set to Clang's `bin` folder, and about
4 GB of disk space. The first build takes about ten minutes, later ones about ten seconds.

Run it from a folder outside `pane-browser`: Cargo would otherwise also apply `pane-browser/.cargo/config.toml`,
which has not been tried with Servo and means building all of it again.

    cargo build --release --manifest-path <path>\pane-browser\servo\Cargo.toml --target-dir <folder>

Then copy `pane-servo.exe` beside `pane-browser.exe`. Adding or removing a crate feature here can also rebuild
all of Servo.

What Servo cannot do: extensions, printing, developer tools, dark pages, `prompt()` boxes. Its main gaps on
sites are video (YouTube stays blank) and some icons (Wikipedia shows them as squares).
