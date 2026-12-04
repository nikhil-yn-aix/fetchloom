# Speed

This page says what to expect from fetchloom on a home or a poor connection, and what the limits are.

The honest first answer is that fetchloom can't make your link faster. What it does is waste less of it. A file already in the shared cache costs no download. A download that dies at 90% picks up where it stopped. A project with ten datasets that haven't changed checks sizes and times instead of asking the network. On a bad link that is most of the difference.

The measured numbers come from the 0.1.0 benchmark, and they go on this page when it has run. Until then the page makes no speed claim, and a figure you read elsewhere isn't one we've checked.

## Where next

[Poor connections](guides/poor-connections.md) shows what a dying download looks like and how resume works. [Cache and placement](concepts/cache-and-placement.md) explains why a second project costs no second download. [How the benchmark works](../dev/performance/method.md) says how the numbers will be taken.
