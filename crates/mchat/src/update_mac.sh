# Новая версия программы на Mac: подождать, пока программа закроется, заменить её папку .app той, что
# лежит на образе, и открыть снова. Запускает это сама программа (update.rs) и сразу уходит.
#
#   sh -c "…" <имя> <номер процесса программы> <образ .dmg> <папка программы .app>
#
# Прежняя версия уходит, только когда новая скопирована целиком. Не вышло — открывается прежняя: она
# посмотрит на свой номер и скажет, что обновиться не удалось.

pid=$1
image=$2
app=$3
place=$(dirname "$app")
name=$(basename "$app")
new="$place/.$name.new"
old="$place/.$name.old"
disk=

say() {
    echo "$(date '+%H:%M:%S') $*"
}

finish() {
    code=$1
    rm -rf "$new"
    say "открываю $app"
    # своя папка данных (так проверяют сборку) остаётся той же
    set -- ${MIXPILOT_STUDIO_DATA:+--env "MIXPILOT_STUDIO_DATA=$MIXPILOT_STUDIO_DATA"} "$app"
    # сразу после закрытия macOS, бывает, ещё считает программу открытой и отвечает ошибкой
    for again in 1 2 3 4 5; do
        open "$@" && break
        sleep 1
    done
    # Образ — последним: прежде чем его отпустить, macOS спрашивает программы, которые следят за
    # дисками, и ждёт ответа до десяти секунд. Человеку ждать этого незачем
    if [ -n "$disk" ]; then
        hdiutil detach "$disk" -quiet || hdiutil detach "$disk" -force -quiet
        rmdir "$disk" && say "образ убран"
    fi
    exit "$code"
}

say "ставлю $image вместо $app, жду, пока закроется процесс $pid"
waited=0
while kill -0 "$pid" 2>/dev/null; do
    waited=$((waited + 1))
    if [ "$waited" -gt 240 ]; then
        say "программа не закрылась за минуту, новая версия не поставлена"
        exit 1
    fi
    sleep 0.25
done

disk=$(mktemp -d "${TMPDIR:-/tmp}/mixpilot-update.XXXXXX") || finish 1
if ! hdiutil attach "$image" -mountpoint "$disk" -nobrowse -readonly -noautoopen -quiet; then
    say "образ не открылся"
    rmdir "$disk"
    disk=
    finish 1
fi
found=
for candidate in "$disk"/*.app; do
    [ -d "$candidate" ] && found=$candidate
done
if [ -z "$found" ]; then
    say "на образе нет программы"
    finish 1
fi

rm -rf "$new" "$old"
if ! ditto "$found" "$new"; then
    say "новая версия не скопировалась"
    finish 1
fi
if ! mv "$app" "$old"; then
    say "прежняя версия не убирается"
    finish 1
fi
if ! mv "$new" "$app"; then
    say "новая версия не встала на место, возвращаю прежнюю"
    mv "$old" "$app"
    finish 1
fi
rm -rf "$old"
say "новая версия на месте"
finish 0
