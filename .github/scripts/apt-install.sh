#!/usr/bin/env bash
# installs ubuntu packages with apt, trying up to three times. each try, the package indexes and
# then the packages, has a time limit, so a stalled mirror ends it instead of holding the job.
# apt waits for a lock another process holds, within that limit. a run that still cannot install
# fails with apt's exit code, and nothing here changes the runner's network or mirror settings.
set -euo pipefail

attempts=3
attempt_limit=${CI_APT_ATTEMPT_TIMEOUT:-120s}
if [[ ! "$attempt_limit" =~ ^[1-9][0-9]*s$ ]]; then
  echo "::error::CI_APT_ATTEMPT_TIMEOUT must be a positive number of seconds ending in s"
  exit 2
fi

# runs as root inside the time limit, through bash -c below; $1 is the seconds apt may wait for
# a lock
# shellcheck disable=SC2329
update_and_install() {
  local options=(-o Acquire::Retries=3 -o Acquire::http::Timeout=30 -o Acquire::https::Timeout=30
    -o "DPkg::Lock::Timeout=$1")
  shift
  apt-get "${options[@]}" update -qq
  apt-get "${options[@]}" install -y -qq "$@"
}

result=0
for (( attempt = 1; attempt <= attempts; attempt++ )); do
  echo "::group::apt: attempt $attempt of $attempts, limited to $attempt_limit"
  result=0
  sudo timeout --verbose --signal=TERM --kill-after=10s "$attempt_limit" \
    bash -c "set -euo pipefail; $(declare -f update_and_install); update_and_install \"\$@\"" \
    bash "${attempt_limit%s}" "$@" || result=$?
  echo '::endgroup::'
  if (( result == 0 )); then
    exit 0
  elif [[ $result == 124 || $result == 137 ]]; then
    echo "::warning::apt attempt $attempt timed out after $attempt_limit"
  else
    echo "::warning::apt attempt $attempt failed with exit code $result"
  fi
  if (( attempt < attempts )); then
    sleep 5
  fi
done
echo "::error::apt could not install $* in $attempts attempts"
exit "$result"
