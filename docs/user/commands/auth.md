# auth

`auth` signs you in to the data sites that keep data private or ask you to accept terms, and shows where each key comes from.

Use it when a command fails with `auth.required` (exit 40). Public data needs no account, so most projects never call it. For cloud buckets and Google Drive, see [private cloud storage](../guides/private-cloud-storage.md).

```text
$ fetchloom auth
  Signed in to none of hf, kaggle, zenodo, figshare, osf, dryad, github, gitlab, s2, earthdata, physionet, aws, google, azure
  hint: public data needs no account. to sign in, run `fetchloom auth login hf`, or another site
```

`fetchloom auth login hf` asks for the key, and asks before saving it. `auth logout <account>` removes it. In scripts, `--with-token` reads the key from stdin. For any other website, `login` takes a host name and one of `--token`, `--header`, `--cookies` or `--browser`.

## Where keys go

Each key lands where that site's own tools read it, so signing in once serves both:

- Hugging Face keys go where `hf auth login` puts them, and Kaggle keys in `~/.kaggle`.
- Website logins go in `.netrc`, which curl and wget read too.
- Everything else goes in the system's credential store. Where there is none, it goes in `credentials.json` in fetchloom's settings folder, readable only by you.

A variable such as `HF_TOKEN` wins over a saved key. [Environment](../reference/environment.md) lists them all.

## Gotchas

- Keys never go in `data.toml` or `data.lock`. fetchloom refuses a link that carries one, since git would share it.
- A key that a site refuses is named, and `auth` says whether the variable or the saved key was refused.
- Competitions and gated datasets also need their terms accepted on the site, in a browser. A key alone won't do.
- `logout` asks first when other tools read the same key file.

## Where next

[Private cloud storage](../guides/private-cloud-storage.md) covers S3, Google and Azure keys and what fetchloom sends where. [Sources](../reference/sources.md) says which kinds of reference need an account.
