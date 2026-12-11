# Third-party notices

`archive-extractor` is licensed under the MIT License (see [LICENSE](LICENSE)).

This file covers third-party components that need special attribution beyond
the standard Rust crate license texts. The complete license texts for all Rust
crate dependencies are in
[THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md), generated from `Cargo.lock`
with `cargo-about`.

Both files must be distributed with the software.

## UnRAR

When built with the default `rar` feature, this project links the UnRAR C++
source embedded by the [`unrar`](https://crates.io/crates/unrar) crate
(MIT/Apache-2.0 wrapper). UnRAR itself is freeware. The license text follows.

```text
 ******    *****   ******   UnRAR - free utility for RAR archives
 **   **  **   **  **   **  ~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~
 ******   *******  ******    License for use and distribution of
 **   **  **   **  **   **   ~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~
 **   **  **   **  **   **         FREE portable version
                                   ~~~~~~~~~~~~~~~~~~~~~

      The source code of UnRAR utility is freeware. This means:

   1. All copyrights to RAR and the utility UnRAR are exclusively
      owned by the author - Alexander Roshal.

   2. UnRAR source code may be used in any software to handle
      RAR archives without limitations free of charge, but cannot be
      used to develop RAR (WinRAR) compatible archiver and to
      re-create RAR compression algorithm, which is proprietary.
      Distribution of modified UnRAR source code in separate form
      or as a part of other software is permitted, provided that
      full text of this paragraph, starting from "UnRAR source code"
      words, is included in license, or in documentation if license
      is not available, and in source code comments of resulting package.

   3. The UnRAR utility may be freely distributed. It is allowed
      to distribute UnRAR inside of other software packages.

   4. THE RAR ARCHIVER AND THE UnRAR UTILITY ARE DISTRIBUTED "AS IS".
      NO WARRANTY OF ANY KIND IS EXPRESSED OR IMPLIED.  YOU USE AT
      YOUR OWN RISK. THE AUTHOR WILL NOT BE LIABLE FOR DATA LOSS,
      DAMAGES, LOSS OF PROFITS OR ANY OTHER KIND OF LOSS WHILE USING
      OR MISUSING THIS SOFTWARE.

   5. Installing and using the UnRAR utility signifies acceptance of
      these terms and conditions of the license.

   6. If you don't agree with terms of the license you must remove
      UnRAR files from your storage devices and cease to use the
      utility.

      Thank you for your interest in RAR and UnRAR.


                                            Alexander L. Roshal
```

## RAR test fixtures

`tests/fixtures/rar/version.rar`, `solid.rar`, `crypted.rar`, and `unicode.rar`
are copied from the published `unrar` crate's `data/` directory
(https://crates.io/crates/unrar), which is distributed under the MIT/Apache-2.0
licenses. They are used only by the test suite.
