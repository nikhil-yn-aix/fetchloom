# search

`search` looks for datasets by name on several data sites at once and prints the exact reference of each match.

Use it when you know a topic but not a link. It downloads nothing, and it works without a project. Then hand the reference to [add](add.md) or [get](get.md). In scripts, search first and give `add` the reference, since `--yes` never picks a dataset for you.

```text
$ fetchloom search fashion mnist --limit 3
  Searching hugging face, kaggle, zenodo, GEO and openneuro for "fashion mnist"
      Found 13 datasets for "fashion mnist", up to 3 from each site
hf:datasets/zalando-datasets/fashion_mnist	zalando-datasets/fashion_mnist	34.4 MiB
kaggle:zalando-research/fashionmnist	Fashion MNIST	68.8 MiB
zenodo:17360336	Unlearning Subsets: MNIST, Colored MNIST and Fashion MNIST
geo:GSE304443	Bcl11a sustains DN2 thymocyte competition to avert thymus autonomy and T-ALL [scRNA&TCR-seq]
openneuro:ds005960	General Info: inst-comp-eeg	57.7 GiB
…
  hint: each site's first 3 matches are shown; `--limit 20` shows up to 20 from each
```

Each line is the reference, the title and, where the site says, the size, separated by tabs. Results change as sites add data, so yours will differ.

## Gotchas

- Without `--source`, it searches Hugging Face, Kaggle, Zenodo, GEO and OpenNeuro. ENA, DANDI, arXiv and Semantic Scholar are searched only when you name them: `--source arxiv`.
- Sizes are what each site lists. Kaggle lists the size of the zip it sends, so a Kaggle dataset takes more space once unpacked: `kaggle:uciml/iris` lists 3.6 KiB and adds 15.0 KiB.
- `--limit` counts per site, not in all, 1 to 20. Five sites with `--limit 5` can give 25 matches, and the `Found` line says `up to 5 from each site`. To get fewer, name fewer sites with `--source`. Without `--limit` you get up to 12 in all, and no more than 3 from any one site.
- A site that is down is left out, and the run says so. The others still answer.
- `fetchloom add iris` and `fetchloom get iris` search too, then ask you to pick at a terminal.

## Where next

[Add data](../guides/add-data.md) covers what to do with a match. [Sources](../reference/sources.md) says how each kind of reference is written. [get](get.md) downloads one without a project.
