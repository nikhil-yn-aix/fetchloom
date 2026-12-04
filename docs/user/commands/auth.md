# auth

`auth` signs you in to the data sites that keep data private or ask you to accept terms, and shows where each key comes from.

Use it when a command fails with `auth.required` (exit 40). Public data needs no account, so most projects never call it. For cloud buckets and Google Drive, see [private cloud storage](../guides/private-cloud-storage.md).

```text
$ fetchloom auth
  Signed in to none of hf, kaggle, zenodo, figshare, osf, dryad, github, gitlab, s2, earthdata, physionet, aws, google, azure
  hint: public data needs no account. to sign in, run `fetchloom auth login hf`, or another site
```

`fetchloom auth login hf` asks for the key, and asks before saving it. `auth logout <account>` removes it. In scripts, `--with-token` reads the key from stdin. For any other website, `login` takes a host name and one of `--token`, `--header`, `--cookies` or `--browser`.

A Hugging Face key lands where `hf auth login` puts it, a Kaggle key in `~/.kaggle` and a website login in `.netrc`, so those tools share it. Other keys, and any site token, header or cookies, stay with fetchloom, in the credential store or `credentials.json`. [Private cloud storage](../guides/private-cloud-storage.md#where-keys-live) lists the places.

## Gotchas

- Keys never go in `data.toml` or `data.lock`. `add` refuses a link that carries one, since git would share it. A one-off `get` can use a signed link.
- A key that a site refuses is named, and `auth` says whether the variable or the saved key was refused.
- Competitions and gated datasets also need their terms accepted on the site, in a browser. A key alone won't do.
- `logout` asks first when other tools read the same key file.

## Where next

[Private cloud storage](../guides/private-cloud-storage.md) covers S3, Google and Azure keys and what fetchloom sends where. [Sources](../reference/sources.md) says which kinds of reference need an account.
