# phys_footprint of processes, as Activity Monitor counts it. usage: mem.py list | mem.py sum <pid> ...
import ctypes, subprocess, sys
lib = ctypes.CDLL("/usr/lib/libproc.dylib")
def footprint(pid):
    buf = (ctypes.c_uint64 * 64)()  # rusage_info_v2: 16 bytes uuid, then u64s; the footprint is the 8th
    return buf[2 + 7] if lib.proc_pid_rusage(int(pid), 2, ctypes.byref(buf)) == 0 else 0
if sys.argv[1] == "list":
    out = subprocess.run(["ps", "-axo", "pid=,comm="], capture_output=True, text=True).stdout
    print(" ".join(l.split()[0] for l in out.splitlines() if "com.apple.WebKit." in l))
else:
    total = 0
    for pid in sys.argv[2:]:
        name = subprocess.run(["ps", "-o", "comm=", "-p", pid], capture_output=True, text=True).stdout.strip().split("/")[-1]
        size = footprint(pid); total += size
        print(f"  {name or 'gone':<34} {size / 1e6:7.1f} MB")
    print(f"  {'together':<34} {total / 1e6:7.1f} MB")
