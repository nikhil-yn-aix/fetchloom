# Private cloud storage

This page shows how to read data behind a login, where fetchloom looks for your keys and keeps its own, and what it contacts and sends.

## You say who gets a key

Public data needs no account. For private data, fetchloom uses the keys your cloud's own tools already keep, and offers them only to the buckets and folders *you* list, in the settings file or an environment variable. `data.toml` and `data.lock` can't add to the list, so a cloned project can't aim your keys at a bucket of its choosing.

| store | list it in | sign in with |
|---|---|---|
| S3, and services that speak its API | `s3_buckets` | AWS keys, a profile, or the AWS CLI's sign-in |
| Google Cloud Storage | `gcs_buckets` | Google's application default credentials |
| Google Drive, shared with some people | `drive_folders` | the same credentials, with a Drive scope |
| Azure Blob Storage | `azure_containers` | `az login`, a SAS (shared access signature) or an account key |

Reads go without a key first, so a public bucket never sees one. The key follows only if the store refuses, and only to the host that refused. With S3, the later requests to that bucket are signed too. An S3 `push` is different: you named its target, so it signs from its first request. For an unlisted private bucket, the error says to add it to `s3_buckets` if you trust it with your AWS keys.

## Where keys live

[`fetchloom auth`](../commands/auth.md) shows who you're signed in to, and `auth login <source>` saves a key once, where that site's own tools read it: Hugging Face keys where `hf auth login` puts them, Kaggle keys in `~/.kaggle`, website logins in `.netrc`. Everything else goes in the system's credential store, or, with none, in `credentials.json` in fetchloom's settings folder. On Linux and macOS only you can read it. On Windows it takes its folder's permissions. Your profile keeps other users out, but a settings folder outside it can be readable by others, and fetchloom warns. The credential store, or a protected profile folder, is the safer home. The cloud keys (AWS, Google, Azure) are the clouds' own; fetchloom reads them and never saves a copy. A variable such as `HF_TOKEN` wins over a saved key; [environment](../reference/environment.md) lists them all.

A key never appears in `data.toml`, `data.lock`, the cache, a log or `--json` output.

## Private S3 buckets

List the bucket as `s3://<bucket>`, or `s3:https://<host>/<bucket>` for another service such as MinIO, in the settings file or `FETCHLOOM_S3_BUCKETS`:

```toml
s3_buckets = ["s3://lab-raw", "s3:https://minio.lab.example:9000/scans"]
```

fetchloom finds keys where the AWS tools do, in this order:

1. `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY` (with `AWS_SESSION_TOKEN` for temporary keys).
2. The profile `AWS_PROFILE` names, else `AWS_DEFAULT_PROFILE`, else `default`, in `~/.aws/credentials` and `~/.aws/config`: keys, a `credential_process`, or a role or SSO sign-in.
3. With neither, the AWS CLI's default chain: a container's or machine's own role.

Roles and SSO need the AWS CLI 2.9 or later; fetchloom asks it for keys only after a listed bucket refused a read, or at once for a push. An expired SSO sign-in says to run `aws sso login`. A listed bucket with no keys stops with `auth.required` (exit 40).

Only the key's id and a signature go out, plus the session token when the keys are temporary; the secret stays on your machine. At another service, keys go only where `AWS_ENDPOINT_URL_S3`, `AWS_ENDPOINT_URL` or the profile's `endpoint_url` points, never to AWS.

## Private Google Drive files

A Drive file shared with *some people*, not with anyone who has the link, is read through Drive's API. A token that reads Drive reads everything its account can see, so fetchloom sends it only where you said: list folders and files in `drive_folders`, by id or sharing link. A folder covers what's inside it.

```sh
fetchloom settings set drive_folders https://drive.google.com/drive/folders/1AbCdEfGhIjKlMnOpQrStUvWxYz012345
fetchloom add drive:folders/1AbCdEfGhIjKlMnOpQrStUvWxYz012345 --as raw
```

You need Google credentials with the `drive.readonly` scope, in one of two ways:

- **A service account**, an account for a program with its own email. Turn on the Drive API in the Google Cloud console, make a service account and a JSON key, and share the folder with the account's email as a viewer. Set `GOOGLE_APPLICATION_CREDENTIALS` to the key file. It reads that folder and nothing else of yours.
- **Your own login.** `gcloud auth application-default login` uses gcloud's own OAuth client, which Google keeps away from Drive ("this app is blocked"). Make an OAuth client of your own, a desktop app with the Drive API on and the `drive.readonly` scope, and sign in through it:

```sh
gcloud auth application-default login --client-id-file=client_secret.json --scopes=https://www.googleapis.com/auth/drive.readonly,https://www.googleapis.com/auth/cloud-platform
```

Google warns that it hasn't verified the app. It's yours, so go on. An external app in testing mode gets logins that expire after 7 days. Google Docs, Sheets, Slides and shortcuts in a private folder are listed as unavailable; add what a shortcut points to. When Drive refuses, the error names the cause.

## Google Cloud Storage and Azure

`gs://<bucket>` and `azure:<account>/<container>` name them, and Cloud Storage works like S3. `add` refuses a link that carries a SAS.

## What fetchloom contacts and sends

fetchloom has no telemetry and no update check. A request goes out only for work a command does:

- Search words go to the sites that search; a reference goes to the site it names, and a DOI to doi.org first.
- A download goes to the file's host, or to a mirror you named, which is asked by SHA-256 alone.
- A key goes over HTTPS to its own host only, never after a redirect leaves it.
- When a pinned file's link and site no longer give it, Software Heritage gets its SHA-256, then the Wayback Machine gets the original link, unless the host is private or a key was used. The Wayback Machine never gets a link with a login or query, or a share link. `fetchloom settings set web_archives false` turns both off.
- Every request says `fetchloom/0.1.1` in its `User-Agent`.

A path on your machine never leaves it. Your repository shares each dataset's reference, links, file names, sizes and SHA-256.

## Where next

[Environment](../reference/environment.md) lists every setting and key variable. [Troubleshooting](../troubleshooting.md) covers `auth.required` and other errors. [Teams](teams.md) shows a mirror, which keeps private data inside your own storage. [Machine learning](../workflows/machine-learning.md) uses sign-in for gated datasets.
