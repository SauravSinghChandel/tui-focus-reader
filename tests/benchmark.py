"""Measure time to first painted frame and process high-water RSS on Linux."""
from pathlib import Path
import os
import pty
import select
from statistics import median
from tempfile import TemporaryDirectory
from time import perf_counter

binary = Path(__file__).resolve().parents[1] / "target/release/reader"
times, rss = [], []
with TemporaryDirectory() as home:
    sample = Path(home) / "sample.md"
    sample.write_text(("# A local document\n\n" + ("A quick paragraph of ordinary prose. " * 8)
                       + "\n\n- **First** item\n- Another item\n\n```rust\nfn main() {}\n```\n\n") * 100)
    for _ in range(15):
        start = perf_counter()
        pid, fd = pty.fork()
        if not pid:
            os.execve(binary, [binary, sample], dict(HOME=home, LANG="C.UTF-8"))
        output = b""
        try:
            while b"%\x1b[0m" not in output:
                if not select.select([fd], [], [], 3)[0]:
                    raise TimeoutError("No frame")
                output += os.read(fd, 8192)
            times.append((perf_counter() - start) * 1000)
            rss.append(int(Path(f"/proc/{pid}/status").read_text().split("VmHWM:")[1].split()[0]))
        finally:
            os.write(fd, b"q")
            os.waitpid(pid, 0)
            os.close(fd)
    print(f"{sample.stat().st_size} bytes, 15 PTY launches | first frame "
          f"median {median(times):.2f} ms, slowest {max(times):.2f} ms | peak RSS {max(rss)/1024:.2f} MiB")
