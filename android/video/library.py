"""Creates the folder with the compiled files of Python and yt-dlp.

    python library.py LIBRARY YT_DLP OUTPUT

LIBRARY is the folder lib/python3.x of a build for Android, YT_DLP the program yt-dlp. Requires the same minor version of
Python as LIBRARY. Compiling when the app is built saves several seconds at each start on a phone.
"""

import importlib.util
import marshal
import struct
import sys
import zipfile
from pathlib import Path, PurePosixPath

# Parts of Python that yt-dlp does not use
UNUSED = {
    "__phello__", "_pyrepl", "config-3.14", "curses", "dbm", "ensurepip", "idlelib", "lib-dynload", "pydoc_data", "site-packages",
    "test", "tkinter", "turtledemo", "unittest", "venv", "wsgiref", "__pycache__", "antigravity.py", "build-details.json",
    "doctest.py", "pydoc.py", "this.py", "turtle.py",
}


def compiled(name: str, source: bytes) -> bytes:
    code = compile(source, name, "exec", dont_inherit=True, optimize=0)
    # The flag 1 stands for a file that is used without comparing it with its source.
    return importlib.util.MAGIC_NUMBER + struct.pack("<I", 1) + bytes(8) + marshal.dumps(code)


def main(library: Path, program: Path, output: Path) -> None:
    version = f"python{sys.version_info.major}.{sys.version_info.minor}"
    if library.name != version:
        raise SystemExit(f"this is {version}, but {library.name} is required")
    files = {}
    for path in sorted(library.rglob("*")):
        name = path.relative_to(library)
        if path.is_file() and not (UNUSED & {name.parts[0]}) and not name.parts[0].startswith("config-") and "__pycache__" not in name.parts:
            files[name.as_posix()] = path.read_bytes()
    with zipfile.ZipFile(program) as archive:
        for name in archive.namelist():
            if not name.endswith("/") and name != "__main__.py":
                files[name] = archive.read(name)
    size = 0
    for name, data in sorted(files.items()):
        path = PurePosixPath(name)
        if path.suffix == ".py":
            path, data = path.with_suffix(".pyc"), compiled(name, data)
        target = output / path
        # The packages for all processors contain the same folder.
        if target.exists() and target.read_bytes() != data:
            raise SystemExit(f"{target} depends on the processor")
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)
        size += len(data)
    print(f"{output}: {len(files)} files, {size >> 10} KB")


main(*map(Path, sys.argv[1:]))
