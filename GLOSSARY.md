# Archive Extractor

A bulk archive-extraction context: scan an input folder for archives, extract each beside its source, isolate per-entry failures, and optionally remove verified sources.

## Language

**Input folder**:
The folder a **Run** scans for **Archives**.
_Avoid_: Source folder, working directory

**Candidate**:
A file in the **Input folder** considered for extraction because its extension or contents identify it as an **Archive**.
_Avoid_: Scan hit, match

**Archive**:
A single compressed container file discovered in the **Input folder**.
_Avoid_: Zip, package

**Format**:
The container and compression scheme of an **Archive**, such as zip, 7z, rar, tar, or gzip.
_Avoid_: Type, kind

**Entry**:
One file, directory, or link recorded inside an **Archive**.
_Avoid_: Member, item, file inside

**Multipart archive**:
An **Archive** whose payload is split across several files.
_Avoid_: Split archive, volume

**Source**:
The **Archive** file on disk, as distinct from its extracted contents.
_Avoid_: Original zip, input file

**Extraction root**:
The folder, named after an **Archive**'s basename, into which its **Entries** are written.
_Avoid_: Destination, output folder, target

**Single-stream archive**:
An **Archive** with one compressed payload and no **Entries**.
_Avoid_: Compressed file, gzip file

**Output file**:
The sibling file produced by extracting a **Single-stream archive**.
_Avoid_: Target file, destination

**Extraction**:
The act and result of writing one **Archive**'s **Entries** into its **Extraction root**, or a **Single-stream archive**'s payload into its **Output file**.
_Avoid_: Unzip, unpack

**Clean extraction**:
An **Extraction** in which every **Entry** was written (or the **Single-stream archive**'s payload was written), no **Entry** was skipped, no extraction error occurred, and the **Archive**'s **Verification tier** vouches for the contents.
_Avoid_: Success, complete

**Skipped entry**:
An **Entry** deliberately not written because it was corrupt, encrypted, unsupported, or unsafe; a skip makes the **Extraction** not clean.
_Avoid_: Failed file, ignored file

**Resumed entry**:
An **Entry** already present at its destination with the expected size, so it is not rewritten during a **Run**.
_Avoid_: Skipped entry, already extracted

**Failed archive**:
An **Archive** that could not be opened or enumerated, or whose **Extraction root** or **Output file** could not be created or written.
_Avoid_: Corrupt zip

**Verification**:
Evidence that an **Archive**'s bytes are intact; the kind of evidence available depends on its **Format**.
_Avoid_: Validation, integrity check

**Verification tier**:
The strongest kind of **Verification** a **Format** can provide: per-entry, per-stream, header-only, or none.
_Avoid_: Checksum level, integrity mode

**Resume**:
Re-running the same command over the same **Input folder** so that already-extracted **Entries** and **Output files** are not rewritten.
_Avoid_: Retry, restart

**Run**:
One scan-and-extract pass over one **Input folder**. A single TUI invocation can contain several runs, each confirmed from the **Setup screen**.
_Avoid_: Session, job, batch

**Setup screen**:
The pre-**Run** TUI screen where the **Input folder** and **Run options** are reviewed and the **Run** is confirmed.
_Avoid_: GUI, start page, settings

**Run options**:
The choices that shape a **Run**: recursive scanning, overwrite, delete-source, jobs, and report path.
_Avoid_: Settings, config, flags

**TUI dashboard**:
The live progress view shown once a **Run** starts: archive table, detail, issues, and summary.
_Avoid_: GUI, interface
