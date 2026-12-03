#!/usr/bin/env bash
set -euo pipefail

pages=$(awk '/^[a-z0-9-]+\.png: [1-9][0-9]*\// {sub(/:$/, "", $1); print $1}' visual-results/compare.log)
[[ -n "$pages" ]] || exit 0

for name in R2_BUCKET R2_ENDPOINT R2_PUBLIC_BASE_URL AWS_ACCESS_KEY_ID AWS_SECRET_ACCESS_KEY; do
  if [[ -z "${!name}" ]]; then
    printf '\nInline previews unavailable: `%s` is not configured.\n' "$name" >> "$GITHUB_STEP_SUMMARY"
    exit 1
  fi
done

prefix="visual-tests/$GITHUB_RUN_ID/$GITHUB_RUN_ATTEMPT"
base="${R2_PUBLIC_BASE_URL%/}/$prefix"
while IFS= read -r page; do
  for kind in baseline current diff; do
    case "$kind" in
      baseline) file="tests/visual-baseline-ci/$page" ;;
      *) file="visual-results/$kind/$page" ;;
    esac
    aws --endpoint-url "$R2_ENDPOINT" s3 cp "$file" "s3://$R2_BUCKET/$prefix/$kind/$page" --content-type image/png --only-show-errors
  done
  printf '\n### %s\n\n| Baseline | Current | Diff |\n| --- | --- | --- |\n| ![Baseline](%s/baseline/%s) | ![Current](%s/current/%s) | ![Diff](%s/diff/%s) |\n' \
    "$page" "$base" "$page" "$base" "$page" "$base" "$page" >> "$GITHUB_STEP_SUMMARY"
done <<< "$pages"
