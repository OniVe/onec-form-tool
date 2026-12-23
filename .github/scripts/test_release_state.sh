#!/usr/bin/env bash
# Автотесты .github/scripts/release-state.sh и политик prepare/cleanup (mock gh в PATH).
# Запуск: bash .github/scripts/test_release_state.sh
set -euo pipefail

script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "${tmp}"' EXIT

mkdir -p "${tmp}/bin"
args_log="${tmp}/gh-args.log"
: > "${args_log}"

cat > "${tmp}/bin/gh" <<'MOCK'
#!/usr/bin/env bash
if [ -n "${MOCK_ARGS_LOG:-}" ]; then
  printf '%s\n' "$*" >> "${MOCK_ARGS_LOG}"
fi
printf '%s' "${MOCK_OUT:-}"
printf '%s' "${MOCK_ERR:-}" >&2
exit "${MOCK_RC:-0}"
MOCK
chmod +x "${tmp}/bin/gh"

export PATH="${tmp}/bin:${PATH}"
export MOCK_ARGS_LOG="${args_log}"
export GITHUB_REPOSITORY="owner/repo"
export GITHUB_REF_NAME="v0.1.0"

# shellcheck source=release-state.sh
source "${script_dir}/release-state.sh"

failures=0
checks=0

check_eq() {
  local name="$1" got="$2" want="$3"
  checks=$((checks + 1))
  if [ "${got}" = "${want}" ]; then
    echo "ok - ${name}"
  else
    echo "not ok - ${name}: want '${want}', got '${got}'" >&2
    failures=$((failures + 1))
  fi
}

check_state() {
  local name="$1" want="$2" out="$3" err="$4" rc="$5" got
  got=$(export MOCK_OUT="${out}" MOCK_ERR="${err}" MOCK_RC="${rc}"; release_state)
  check_eq "${name}" "${got}" "${want}"
}

# release_state: успешные ответы API.
check_state "published complete" "ok false a,b,c" "false|a,b,c|" "" 0
check_state "published other set" "ok false a,b" "false|a,b|" "" 0
check_state "published with trailing newline" "ok false a,b" $'false|a,b|\n' "" 0
check_state "published empty assets" "ok false " "false||" "" 0
check_state "draft partial" "ok true a" "true|a|" "" 0
check_state "draft empty assets" "ok true " "true||" "" 0

# release_state: 404 — единственный признак missing.
check_state "404 -> missing" "missing" "" "gh: Not Found (HTTP 404)" 1
check_state "404 with trailing newline" "missing" "" $'gh: Not Found (HTTP 404)\n' 1

# release_state: любые другие ошибки/мусор — error (никогда не missing/ok).
check_state "500 -> error" "error" "" "gh: Internal Server Error (HTTP 500)" 1
check_state "network -> error" "error" "" "error connecting to api.github.com" 1
check_state "404 text in stdout only -> error" "error" "gh: Not Found (HTTP 404)" "" 1
check_state "garbage exit 0 -> error" "error" "garbage" "" 0
check_state "empty exit 0 -> error" "error" "" "" 0
check_state "newline in names -> error" "error" $'false|a\nb|' "" 0
check_state "cr in names -> error" "error" $'false|a\rb|' "" 0
check_state "tab in names -> error" "error" $'false|a\tb|' "" 0
check_state "extra pipe -> error" "error" "false|a|b|" "" 0
check_state "missing trailing pipe -> error" "error" "false|a,b" "" 0
check_state "bad draft token -> error" "error" "maybe|a|" "" 0

# Проверка вызова gh api: endpoint тега и --jq.
: > "${args_log}"
got=$(export MOCK_OUT="false|a,b|" MOCK_ERR="" MOCK_RC=0; release_state)
check_eq "gh api state" "${got}" "ok false a,b"
args=$(tail -n 1 "${args_log}")
case "${args}" in
  *"api repos/owner/repo/releases/tags/v0.1.0"*"--jq"*)
    check_eq "gh api endpoint and --jq" "ok" "ok" ;;
  *)
    check_eq "gh api endpoint and --jq (${args})" "bad" "ok" ;;
esac

# Политика prepare: skip только для полного опубликованного набора; fail для
# опубликованного с другим набором и error; черновик/отсутствие — create.
check_eq "prepare missing" "$(release_prepare_action missing "a,b")" "create"
check_eq "prepare draft partial" "$(release_prepare_action "ok true a" "a,b")" "create"
check_eq "prepare draft complete" "$(release_prepare_action "ok true a,b" "a,b")" "create"
check_eq "prepare draft empty" "$(release_prepare_action "ok true " "a,b")" "create"
check_eq "prepare published complete" "$(release_prepare_action "ok false a,b" "a,b")" "skip"
check_eq "prepare published other" "$(release_prepare_action "ok false a,c" "a,b")" "fail"
check_eq "prepare published superset" "$(release_prepare_action "ok false a,b,c" "a,b")" "fail"
check_eq "prepare published empty" "$(release_prepare_action "ok false " "a,b")" "fail"
check_eq "prepare error" "$(release_prepare_action error "a,b")" "fail"
check_eq "prepare empty state" "$(release_prepare_action "" "a,b")" "fail"
check_eq "prepare garbage" "$(release_prepare_action "garbage" "a,b")" "fail"

# Политика cleanup: удалять можно только черновик (ok true ...).
check_eq "cleanup draft partial" "$(release_cleanup_action "ok true a")" "delete"
check_eq "cleanup draft complete" "$(release_cleanup_action "ok true a,b")" "delete"
check_eq "cleanup draft empty" "$(release_cleanup_action "ok true ")" "delete"
check_eq "cleanup published" "$(release_cleanup_action "ok false a,b")" "keep"
check_eq "cleanup published empty" "$(release_cleanup_action "ok false ")" "keep"
check_eq "cleanup missing" "$(release_cleanup_action missing)" "keep"
check_eq "cleanup error" "$(release_cleanup_action error)" "keep"
check_eq "cleanup empty state" "$(release_cleanup_action "")" "keep"

if [ "${failures}" -ne 0 ]; then
  echo "FAILED: ${failures}/${checks} checks failed" >&2
  exit 1
fi
echo "all ${checks} release-state checks passed"
