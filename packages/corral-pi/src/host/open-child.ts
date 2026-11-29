// Open a name relative to a retained directory descriptor, never by a second path lookup.
import { openSync } from "node:fs";
import { join } from "node:path";
import { dlopen, FFIType, ptr, read } from "bun:ffi";

function loadFileOps() {
  const apple = process.platform === "darwin";
  const errno = apple ? "__error" : "__errno_location";
  // Three fixed arguments: no O_CREAT, so Darwin's variadic mode is never read.
  const { symbols } = dlopen(apple ? "libSystem.B.dylib" : "libc.so.6", {
    openat: { args: [FFIType.i32, FFIType.ptr, FFIType.i32], returns: FFIType.i32 },
    [errno]: { args: [], returns: FFIType.ptr },
  });
  return { openat: symbols.openat, errno: symbols[errno]!, cloexec: apple ? 0x01000000 : 0o2000000 };
}
let native: ReturnType<typeof loadFileOps> | null | undefined;

/** `openat(dir, name, flags)`; `name` is one component chosen by the caller, never by metadata. */
export function openChild(dir: number, name: string, flags: number): number {
  // Darwin's /dev/fd is not a traversable alias to the directory.
  if (native === undefined) {
    try { native = loadFileOps(); }
    catch (error) {
      if (process.platform !== "linux") throw error;
      native = null; // Linux without glibc still has descriptor-relative procfs paths.
    }
  }
  if (!native) return openSync(join("/proc/self/fd", String(dir), name), flags);
  const child = Buffer.from(`${name}\0`);
  const fd = native.openat(dir, ptr(child), flags | native.cloexec) as number;
  if (fd >= 0) return fd;
  const missing = read.i32(native.errno() as number) === 2;
  throw Object.assign(new Error(`could not open ${name}`), { code: missing ? "ENOENT" : "EIO" });
}
