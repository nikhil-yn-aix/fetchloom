<div class="fl-home" markdown>

<div class="fl-intro" markdown>

# The same research data on every machine

<p class="fl-lede">fetchloom adds a dataset to your project and records each file's size and <span style="white-space: nowrap">SHA-256</span> in data.lock. One shared cache keeps every file once, and anyone who clones the project gets exactly the same bytes.</p>

<p class="fl-step">Install it</p>

```sh
curl -LsSf https://github.com/nikhil-yn-aix/fetchloom/releases/latest/download/install.sh | sh
```

<p class="fl-aside" markdown>On Windows, or with pip, apt or Rust: [Install](user/start/install.md).</p>

<p class="fl-step">Add your first dataset</p>

```sh
fetchloom add https://huggingface.co/datasets/scikit-learn/iris
```

</div>

<figure class="fl-label" data-file="Iris.csv">
<figcaption>Like a specimen in a collection, every file is pinned with a label: where it came from, its size and its <span style="white-space: nowrap">SHA-256</span>.</figcaption>
</figure>

<div class="fl-where fl-mine" markdown>

<p class="fl-step">On your machine</p>

```text
$ fetchloom add https://huggingface.co/datasets/scikit-learn/iris
```

</div>

<div class="fl-where fl-theirs" markdown>

<p class="fl-step">On a teammate's machine, after <code>git clone</code></p>

```text
$ fetchloom sync
```

</div>

<nav class="fl-routes" aria-label="Guides" markdown>

- [Install](user/start/install.md) Get it on your machine and check that it runs
- [Your first project](user/start/first-project.md) Add a dataset, use its path in code, undo it
- [Commands](user/commands/README.md) What each command is for, with real examples
- [Reference](user/reference/README.md) Files, settings, exit codes and JSON, exactly
- [Developer guide](dev/README.md) How fetchloom is built, tested and measured

</nav>

</div>
