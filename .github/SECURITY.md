# Security

fetchloom reads cloud keys and tokens and writes what it downloads into your projects, so please report a weakness privately, before it is public.

## How to report

Use GitHub's private vulnerability reporting: [report a vulnerability](https://github.com/nikhil-yn-aix/fetchloom/security/advisories/new) opens an advisory only the maintainer can read. Include what an attacker can do and what they need for it, the output of `fetchloom --version -v` and your system, and the smallest steps that show it.

Please don't open a public issue, discussion or pull request about it until a fix is out.

## What is in scope

- The `fetchloom` command and its Python helper, including how they handle untrusted input: a `data.toml` in a repository you clone, a server's answer, an archive or a cookie database
- How they keep keys and tokens, and what they send where. [Private cloud storage](https://nikhil-yn-aix.github.io/fetchloom/user/guides/private-cloud-storage/) says what fetchloom contacts and sends
- The release files, installers, Debian packages and apt repository, and the workflows that build them

Out of scope: flaws in the services fetchloom talks to, such as Zenodo or Hugging Face (tell them instead), and attacks that need someone who already controls your account or machine.

## How fast you hear back

You get a first answer within seven days. A confirmed weakness gets a fix and a published advisory.

## Supported versions

| Version | Security fixes |
|---|---|
| The latest release | Yes |
| Older releases | No; upgrade to the latest |
