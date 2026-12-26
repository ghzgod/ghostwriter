#!/usr/bin/env bash
# GitHub sometimes has no free Mac and gives a job up before it starts. That
# says nothing about the code, so it must not fail the run (and send an email).
# A job that never started has no runner name and no steps.
#
#   mac-jobs.sh fetch <run id> <jobs.json>       save the run's jobs, every attempt
#   mac-jobs.sh check <jobs.json> <platform>...  exit 1 unless each Mac passed or
#                                                is still waiting for a turn
#   mac-jobs.sh retry <jobs.json>                print the id of a job to run again
#
# A rerun lists only the jobs it ran, so one attempt alone can hide a Mac that
# never had its turn. Each job is judged by its newest attempt instead, and a
# platform with no job at all fails. After MAX_TRIES without a Mac, `check`
# fails, so a commit never tested on one is not missed.
set -euo pipefail
MAX_TRIES=5
mode="${1:?fetch, check or retry}"
shift

# Every finished Mac job as {name, id, tries, state}, newest attempt only.
# "Mac result" is the job that runs this script. Steps count as well as the
# conclusion: a job allowed to fail may be reported as a success.
summary='
  def never_started:
    (.runner_name // "") == "" and (.steps | length) == 0
    and (.conclusion | IN("success", "skipped") | not);
  def state:
    if .status != "completed" then "unfinished"
    elif never_started then "waiting"
    elif .conclusion == "success"
      and (any(.steps[]; .conclusion | IN("failure", "timed_out", "cancelled")) | not)
    then "passed"
    else "failed" end;
  [.jobs[] | select((.name | test("macos")) and (.name | endswith("Mac result") | not))]
  | unique_by(.id) | group_by(.name)
  | map(sort_by(.run_attempt, .id)
      | {name: .[0].name, id: .[-1].id, state: (.[-1] | state),
         tries: (map(select(state == "waiting")) | length)})'

case "$mode" in
  fetch)
    run="${1:?run id}"
    out="${2:?jobs.json}"
    gh api --paginate "repos/$GITHUB_REPOSITORY/actions/runs/$run/jobs?filter=all&per_page=100" |
      jq -s '{jobs: (map(.jobs) | add)}' >"$out"
    ;;
  check)
    jobs="${1:?jobs.json}"
    shift
    [ "$#" -gt 0 ] || { echo "::error::No Mac named to check"; exit 1; }
    bad=0
    for platform in "$@"; do
      # The name holds the platform as "(macos-26)" or "(macos-26, --target ...)".
      found="$(jq -r --arg p "$platform" "$summary"'
        | map(select(.name | split("[(), ]+"; null) | index($p)))
        | .[] | "\(.state)\t\(.tries)\t\(.name)"' "$jobs")"
      if [ -z "$found" ]; then
        echo "::error::No job ran for $platform"
        bad=1
        continue
      fi
      while IFS=$'\t' read -r state tries name; do
        case "$state" in
          passed) echo "Passed: $name" ;;
          waiting)
            if [ "$tries" -ge "$MAX_TRIES" ]; then
              echo "::error::GitHub had no free Mac in $tries tries, so this was never checked: $name"
              bad=1
            else
              echo "::notice::GitHub had no free Mac; this runs again by itself: $name"
            fi
            ;;
          *)
            echo "::error::Not passed ($state): $name"
            bad=1
            ;;
        esac
      done <<<"$found"
    done
    exit "$bad"
    ;;
  retry)
    # One at a time: GitHub takes no second rerun while the first is running,
    # and its end starts the retry workflow again for the next. A run that
    # really failed on another Mac is left alone.
    jq -r --argjson max "$MAX_TRIES" "$summary"'
      | if any(.[]; .state == "failed") then empty
        else first(.[] | select(.state == "waiting" and .tries < $max) | .id) end' \
      "${1:?jobs.json}"
    ;;
  *)
    echo "Unknown mode: $mode" >&2
    exit 2
    ;;
esac
