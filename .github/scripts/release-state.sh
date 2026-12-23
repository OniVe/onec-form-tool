#!/usr/bin/env bash
# Состояние GitHub-релиза текущего тега (для job publish-release):
#   missing | "ok <draft> <names>" | error
# Контракт: «не знаем» (error) никогда не путается с «неполный»; 404 — единственный признак
# missing; stderr отделён от значения (посторонний вывод gh не ломает разбор), поля валидируются.
# Политики fail-closed:
#   release_prepare_action — skip (опубликован полный ожидаемый набор), create (релиза нет
#     или это черновик), fail (error или опубликованный релиз с другим набором ассетов);
#   release_cleanup_action — delete только для черновика (ok true ...); опубликованный
#     релиз (ok false ...), missing и error не трогаем никогда.

release_state() {
  local api err out draft names
  api="repos/${GITHUB_REPOSITORY}/releases/tags/${GITHUB_REF_NAME}"
  err=$(mktemp)
  if out=$(gh api "${api}" \
      --jq '"\(.draft)|\([.assets[].name] | sort | join(","))|"' 2>"${err}"); then
    rm -f "${err}"
    case "${out}" in
      "true|"*"|" | "false|"*"|") ;;
      *) echo "error"; return 0 ;;
    esac
    out=${out%|}
    case "${out}" in
      *"|"*) ;;
      *) echo "error"; return 0 ;;
    esac
    draft=${out%%|*}
    names=${out#*|}
    case "${names}" in
      *"|"* | *$'\n'* | *$'\r'* | *$'\t'*) echo "error"; return 0 ;;
    esac
    echo "ok ${draft} ${names}"
    return 0
  fi
  if grep -qF "(HTTP 404)" "${err}"; then
    echo "missing"
  else
    echo "error"
  fi
  rm -f "${err}"
}

# Действие перед созданием черновика: $1 — состояние release_state, $2 — want_names.
release_prepare_action() {
  local state="$1" want="$2"
  case "${state}" in
    "missing") echo "create" ;;
    "ok true "*) echo "create" ;;
    "ok false ${want}") echo "skip" ;;
    *) echo "fail" ;;
  esac
}

# Действие cleanup: удалять можно только черновик (ok true ...).
release_cleanup_action() {
  local state="$1"
  case "${state}" in
    "ok true "*) echo "delete" ;;
    *) echo "keep" ;;
  esac
}
