# Use per-format Rust backends, not libarchive or external 7z

Supporting the common formats through one C library or an external `7z` would trade away the per-entry error isolation that is this tool's reason to exist: libarchive requires system development headers and offers coarser recovery control, while an external `7z` has no RAR handler on the target machine and gives only coarse progress. We implement one backend per format family in Rust — zip, 7z, tar plus stream decompressors, and embedded unrar for RAR — behind a common entry-reading interface. Exotic containers (cab, iso, arj, lzh, cpio, rpm, xar, wim, dmg) stay out of scope because they would force that external dependency. The cost is more adapters and a C++ build for RAR; the benefit is a self-contained binary whose skip semantics we control.

## Considered Options

- `compress-tools`/libarchive: uniform API, but needs libarchive development headers and cannot express per-entry recovery cleanly.
- Shelling out to `7z`: simple, but no RAR support here, brittle progress parsing, and no control over partial files.
- Zip-only: smallest scope, rejected because the required formats include 7z, RAR, and tar.*.
