# the tools the full gate in docs/dev/README.md needs, for codespaces and dev containers.
# rust-toolchain.toml picks the compiler. python/test_workflows.py holds the versions and x86_64
# hashes below to the ones ci.yml pins
FROM mcr.microsoft.com/devcontainers/rust:2-trixie

ARG PIN_UV=0.13.7
ARG PIN_UV_SHA256=c5221ff41b7892bfc223543883600125f6a47fe845093e0f5bdff4f359196d83
ARG PIN_UV_SHA256_ARM64=71279f8d3c67241e807b9d8db872d1bf541579fb9f08b7d1eb1682196d1e57dc
ARG PIN_RUFF=0.17.4
ARG PIN_RUFF_SHA256=3ab2b34aeacdbc1ea5c529cdbda3e05792633d587228123fd09f3b5a0facb27a
ARG PIN_RUFF_SHA256_ARM64=b939676db4532f748dc38c41361a29260f18b3e24a787d46d9278e449c25c2cf
ARG PIN_TYPOS=1.52.0
ARG PIN_TYPOS_SHA256=6155d4114f9a0f5b8f6d4fda96266c9d5f6add71df80da7f684ee5e72eb14588
ARG PIN_TYPOS_SHA256_ARM64=63b7d4478d467a61fe47cdb3162f720c6797856e61a04f7e125d1cdc282488b8
ARG PIN_SHELLCHECK=0.11.0
ARG PIN_SHELLCHECK_SHA256=8c3be12b05d5c177a04c29e3c78ce89ac86f1595681cab149b65b97c4e227198
ARG PIN_SHELLCHECK_SHA256_ARM64=12b331c1d2db6b9eb13cfca64306b1b157a86eb69db83023e261eaa7e7c14588

# time: the bench tests run GNU time. fish: tests ci runs on linux
RUN apt-get update \
    && apt-get install -y --no-install-recommends fish time xz-utils \
    && rm -rf /var/lib/apt/lists/*

RUN set -eu; \
    case "$(uname -m)" in \
        x86_64) arch=x86_64; uv="$PIN_UV_SHA256"; ruff="$PIN_RUFF_SHA256"; typos="$PIN_TYPOS_SHA256"; shellcheck="$PIN_SHELLCHECK_SHA256" ;; \
        aarch64) arch=aarch64; uv="$PIN_UV_SHA256_ARM64"; ruff="$PIN_RUFF_SHA256_ARM64"; typos="$PIN_TYPOS_SHA256_ARM64"; shellcheck="$PIN_SHELLCHECK_SHA256_ARM64" ;; \
        *) echo "no tools for $(uname -m)" >&2; exit 1 ;; \
    esac; \
    fetch() { curl --proto =https --tlsv1.2 -fsSL --retry 3 -o "$1" "$2"; echo "$3  $1" | sha256sum --check --strict; }; \
    cd "$(mktemp -d)"; \
    fetch uv.tar.gz "https://github.com/astral-sh/uv/releases/download/$PIN_UV/uv-$arch-unknown-linux-gnu.tar.gz" "$uv"; \
    fetch ruff.tar.gz "https://github.com/astral-sh/ruff/releases/download/$PIN_RUFF/ruff-$arch-unknown-linux-gnu.tar.gz" "$ruff"; \
    fetch typos.tar.gz "https://github.com/crate-ci/typos/releases/download/v$PIN_TYPOS/typos-v$PIN_TYPOS-$arch-unknown-linux-musl.tar.gz" "$typos"; \
    fetch shellcheck.tar.xz "https://github.com/koalaman/shellcheck/releases/download/v$PIN_SHELLCHECK/shellcheck-v$PIN_SHELLCHECK.linux.$arch.tar.xz" "$shellcheck"; \
    tar -xJf shellcheck.tar.xz --strip-components=1 -C /usr/local/bin "shellcheck-v$PIN_SHELLCHECK/shellcheck"; \
    tar -xzf uv.tar.gz --strip-components=1 -C /usr/local/bin "uv-$arch-unknown-linux-gnu/uv"; \
    tar -xzf ruff.tar.gz --strip-components=1 -C /usr/local/bin "ruff-$arch-unknown-linux-gnu/ruff"; \
    tar -xzf typos.tar.gz -C /usr/local/bin ./typos; \
    rm -rf "$PWD"
