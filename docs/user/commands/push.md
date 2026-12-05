# push

`push` copies the files `data.lock` lists into a mirror, a folder or an S3 bucket that holds files by their SHA-256, so other machines can get them without the data site.

Use it to share data with a lab, to keep a copy when a site might change or vanish, or to make a mirror that [drop](drop.md) can trust. It never changes the project.

```text
$ fetchloom push --to /mnt/lab/fetchloom
    Started a mirror in /mnt/lab/fetchloom
     Pushed 3 files · 16.6 KiB to /mnt/lab/fetchloom
         Ok every file iris needs is on the mirror
```

Anyone then asks that mirror before the data sites, with `--mirror /mnt/lab/fetchloom` or the `mirrors` setting. fetchloom asks mirrors before data sites, and checks every file against its pin, so a mirror can't change your bytes.

Files come from the cache, then from your data folder, and are downloaded when neither has them. `--dry-run` says what would be downloaded, copied or already there. Its JSON counters, `copied` and `copied_bytes` included, are what would be copied.

## Gotchas

- An empty or missing folder, or a bucket prefix with no `fetchloom-mirror` file, becomes a mirror. A folder that holds other files and no `fetchloom-mirror` file is refused, so a mistyped path can't scatter files.
- For S3, write `s3://bucket/prefix`. Files go up once, S3 checks each against its SHA-256, and they're signed with the AWS keys fetchloom finds. If a key is refused, the error names what the bucket's policy must allow. Another S3 service takes `s3:https://host:port/bucket/prefix`.
- A web address can be read as a mirror but not pushed to.
- Without `--verify`, a file of the right size counts as there. On a folder mirror, `--verify` reads each copy back and replaces a wrong one. An S3 target refuses it, since S3 already checked each file against its SHA-256.
- `push_to` in settings, or `FETCHLOOM_PUSH_TO`, names a default target, so `push` needs no `--to`.
- A dataset not downloaded yet is skipped with a warning when you name none.

## Where next

[Teams](../guides/teams.md) shows a shared mirror in use. [Private cloud storage](../guides/private-cloud-storage.md) covers S3 keys. [Environment](../reference/environment.md) lists `mirrors`, `mirrors_only` and `push_to`.
