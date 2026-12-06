# Changelog

## 0.1.0

The first release. fetchloom puts the exact data a project needs onto any machine with one command.

- `fetchloom add` records a dataset in `data.toml` and pins its files by SHA-256 in `data.lock`, from a link, a DOI or a source such as Zenodo, Hugging Face, Kaggle or S3.
- `fetchloom sync` places the same bytes in `data/` on every machine from one shared cache, and never loses an edit you made to a placed file.
- `get` downloads one link without a project, and `search` finds datasets.
- Kaggle dataset files download as the zip Kaggle stores, about a third the bytes of a large text file, and are taken out and checked against the same pins. `data.lock` doesn't change.
- Installers for Linux, macOS and Windows, Python wheels, Debian packages and an apt repository. Release files carry a checksum and a build attestation, and the apt repository is signed.
- A download of 256 KiB or less is written to the cache in one step, which makes many small files faster to fetch.
- Placing cached files into a new project waits on fewer disk flushes. The `.gitignore` in `.fetchloom` takes its name without one, and on XFS a reflink of a cached file does too.
