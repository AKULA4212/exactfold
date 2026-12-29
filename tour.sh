#!/usr/bin/env bash
# Offline tour of a trusted ExactFold binary. Run with Bash on Linux.
set -euo pipefail
shopt -s inherit_errexit
umask 077
ru=0
usage() { printf '%s\n' 'bash tour.sh [--ru] [path/to/exactfold]'; }
case "${1-}" in
    --help|-h) usage; exit 0 ;;
    --ru) ru=1; shift ;;
esac
(( $# <= 1 )) || { usage >&2; exit 2; }
say() { if (( ru )); then printf '%s\n' "$2"; else printf '%s\n' "$1"; fi; }
fail() { say "$1" "$2" >&2; exit 1; }
program=${1-}
if [[ -z "$program" ]]; then program=$(type -P exactfold || true); fi
[[ -f "$program" && -x "$program" ]] ||
    fail 'Pass the path to ExactFold 0.5.0 or later.' 'Укажите путь к ExactFold 0.5.0 или новее.'
program=$(realpath -- "$program")
work=$(mktemp -d -- /tmp/exactfold-tour.XXXXXXXXXX)
readonly work
trap 'rm -r -- "$work"' EXIT
cd -- "$work"
ef() {
    env -i PATH=/usr/bin:/bin LC_ALL=C.UTF-8 HOME="$work" XDG_RUNTIME_DIR="$work" \
        EXACTFOLD_SESSION=tour "$program" "$@"
}
version=$(ef --version)
ef --help > options
grep -Fq -- '--issues' options ||
    fail 'Update to ExactFold 0.5.0 or later.' 'Обновите ExactFold до версии 0.5.0 или новее.'
tokens() {
    local file count sum=0
    for file in "$@"; do
        count=$(ef --count "$file") || return 1
        [[ $count =~ ^[0-9]+$ ]] || return 1
        sum=$((sum + count))
    done
    printf '%d\n' "$sum"
}
command_cost() { printf '%s' "$1" | ef --count; }
check_original() {
    local id
    id=$(sha256sum -- "$1")
    ef get "${id:0:16}" | cmp - "$1"
}
# The two modeled command strings exclude the test harness and its checks.
row() {
    local before after
    [[ $3 =~ ^[0-9]+$ && $4 =~ ^[0-9]+$ ]] || fail 'Counting failed' 'Не удалось подсчитать токены'
    before=$(command_cost "$5")
    after=$(command_cost "$6")
    [[ $before =~ ^[0-9]+$ && $after =~ ^[0-9]+$ ]] || exit 1
    printf '%s\n' "$6" | sed 's/^/  /'
    printf '  %s   %d → %d   (%+d)\n' "$(say "$1" "$2")" \
        "$(($3 + before))" "$(($4 + after))" "$(($4 + after - $3 - before))"
}
printf 'ExactFold %s  ·  o200k_base\n' "$version"
say 'Generated examples. Tokens for output + command. Negative means fewer.' \
    'Учебные примеры. Токены вывода и команды. Минус означает экономию.'
printf '\n'

evidence() { sed 's/^/    /'; printf '\n'; }

# 1. Count both reads, including the first response and both label arguments.
seq 1 800 > before
sed '400s/.*/changed/' before > after
ef -k report before > first
ef -k report after > second
check_original before
check_original after
grep -Fxq -- '-400' second
grep -Fxq -- '+changed' second
ef get @report 400:400 > line
grep -Fxq changed line
row 'Repeated report, two reads' 'Два чтения отчёта' \
    "$(tokens before after)" "$(tokens first second)" \
    $'cat before\ncat after' $'exactfold -k report before\nexactfold -k report after'

grep -Ex '[-]400|[+]changed' second | evidence
# 2. Capture stderr once and read one line back from the retained snapshot.
for ((i=1; i<=450; i++)); do
    if (( i == 237 )); then
        printf 'FATAL check failed at server.rs:72 expected 201 got 503\n'
    else
        printf 'worker %s replied 200 in %dms\n' "$i" "$((i % 11))"
    fi
done > log
printf '%s\n' 'echo 1 >>runs' 'cat log >&2' 'exit 17' > check.sh
code=0
ef run --issues -b 160 -- bash check.sh > preview || code=$?
[[ $code == 17 ]] || fail 'Unexpected exit status' 'Неожиданный код выхода'
grep -Fq 'FATAL check failed at server.rs:72' preview
size=$(tokens preview)
(( size <= 160 ))
ef get last 224:225,248 > detail
{
    printf '[L224:225]\n'
    sed -n '224,225p' log
    printf '[L248]\n'
    sed -n '248p' log
} | cmp - detail
check_original log
[[ $(cat runs) == 1 ]]
row 'Failed check and two follow-up blocks' 'Ошибка и два фрагмента журнала' \
    "$(tokens log)" "$(tokens preview detail)" \
    'bash check.sh' $'exactfold run --issues -b 160 -- bash check.sh\nexactfold get last 224:225,248'

grep -F 'FATAL check' preview | evidence
evidence < detail
# 3. A text patch with two replacements and real hunk coordinates.
cat > edit.diff <<'PATCH'
diff --git a/config.ini b/config.ini
index 288ef5d..825b4fa 100644
--- a/config.ini
+++ b/config.ini
@@ -1,8 +1,8 @@
 [worker]
 retries=3
 interval=5
-timeout=12
+timeout=15
 transport=http
 pool=3
-verbose=false
+verbose=true
 parallel=4
PATCH
ef --changes edit.diff > edits
check_original edit.diff
grep -E '^[+-][a-z]' edit.diff > signed
grep -E '^[+-]' edits | cmp - signed
grep -Fxq '@@ -4 +4' edits
grep -Fxq '@@ -7 +7' edits
row 'All four edit rows' 'Все четыре изменённые строки' \
    "$(tokens edit.diff)" "$(tokens edits)" 'cat edit.diff' 'exactfold --changes edit.diff'

evidence < signed
# 4. A traceback gives a line. Return the complete enclosing function.
if grep -Fq -- '--at ' options; then
    for ((i=1; i<=60; i++)); do
        printf 'def handle_%d(value):\n    step = %d\n    return value + step\n\n' "$i" "$i"
    done > handlers.py
    ef --at 99 handlers.py > enclosing
    sed -n '97,99p' handlers.py | cmp - <(tail -n +2 enclosing)
    check_original handlers.py
    row 'Find the function containing line 99' 'Найти функцию, содержащую строку 99' \
        "$(tokens handlers.py)" "$(tokens enclosing)" 'cat handlers.py' 'exactfold --at 99 handlers.py'
    evidence < enclosing
fi

# 5. Both paths start with the same preview. Verify every byte at the join.
if grep -Fq -- '--after-preview ' options; then
    for ((i=1; i<=260; i++)); do
        printf 'item%d=雪%d/' "$i" "$((i * 3))"
    done > record
    ef -b 400 record > first
    id=$(sha256sum record)
    id=${id:0:16}
    grep -Fq -- "exactfold get $id" first
    ef get "$id" --after-preview 400 > rest
    grep -q '^1+|' rest
    start=$(sed -n '2s/^1|//p' first)
    finish=$(sed -n '2s/^1+|//p' rest)
    [[ "$start" == *… ]]
    printf '%s%s' "${start%…}" "$finish" | cmp - record
    check_original record
    again=$'exactfold -b 400 record\nexactfold get '"$id"
    row 'After the same preview, full read vs missing suffix' \
        'После одного и того же обзора, полный текст или недостающий конец строки' \
        "$(tokens first record)" "$(tokens first rest)" "$again" "$again --after-preview 400"
    say 'If you already need everything, read the full text once.' \
        'Если заранее нужен весь текст, дешевле прочитать его целиком один раз.'
    printf '\n'
fi

# 6. Reuse an existing snapshot. Count both commands and responses.
if grep -Fq -- '--each ' options; then
    id=$(sha256sum handlers.py)
    id=${id:0:16}
    ef get "$id" --at 98 > one
    ef get "$id" --at 99 > two
    ef get "$id" --at 98,99 > both
    tail -n +2 one | cmp - <(tail -n +2 two)
    tail -n +2 one | cmp - <(tail -n +3 both)
    row 'Two hits in one function' 'Два совпадения в одной функции' \
        "$(tokens one two)" "$(tokens both)" \
        "exactfold get $id --at 98"$'\n'"exactfold get $id --at 99" \
        "exactfold get $id --at 98,99"
    evidence < both

    printf '{"builds":[' > builds.json
    printf '{"columns":["/id","/ok"],"rows":[' > expected
    for ((i=1; i<=12; i++)); do
        ok=true
        if ((i==8)); then ok=false; fi
        if ((i>1)); then printf ',' >> builds.json; printf ',' >> expected; fi
        printf '{"id":%d,"ok":%s,"platform":"Linux","artifact":"cli-%d.zip"}' "$i" "$ok" "$i" >> builds.json
        printf '[%d,%s]' "$i" "$ok" >> expected
    done
    printf ']}\n' >> builds.json
    printf ']}\n' >> expected
    ef --each /builds -p /id -p /ok builds.json > table
    tail -n +2 table | cmp - expected
    check_original builds.json
    row 'Two fields per build' 'Два поля каждой сборки' \
        "$(tokens builds.json)" "$(tokens table)" \
        'cat builds.json' 'exactfold --each /builds -p /id -p /ok builds.json'
    evidence < table
fi

# 7. A very short result costs more to wrap.
printf 'OK\n' > tiny
ef < tiny > same
cmp tiny same
row 'Short result' 'Короткий ответ' "$(tokens tiny)" "$(tokens same)" \
    'cat tiny' 'cat tiny | exactfold'
evidence < same
say 'Passed. All originals matched. Exit 17 was preserved. The test ran once.' \
    'Готово. Оригиналы совпали. Код выхода 17 сохранён. Тест выполнен один раз.'
say 'Extra verification reads are excluded. A preview may omit details.' \
    'Дополнительные проверки не учтены в стоимости. В обзоре видна только часть данных.'
