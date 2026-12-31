#!/system/bin/sh

exec >/dev/null
set -f
umask 077

session=/data/local/tmp/adb-device-manager-screen-keyboard
setting=show_ime_with_hard_keyboard
producer_pid=
monitor_pids=
written=0

fail() {
	printf '%s\n' "$1" >&2
	exit 1
}

read_setting() {
	settings --user "$android_user" get secure "$setting" 2>/dev/null
}

valid_setting() {
	case "$1" in
		0|1|null) return 0 ;;
		*) return 1 ;;
	esac
}

set_keyboard() {
	[ "$1" = "$expected" ] && return 0

	current=$(read_setting) && valid_setting "$current" ||
		fail '화면 키보드 설정을 읽을 수 없습니다.'

	if [ "$current" != "$expected" ]; then
		# 세션 도중 외부에서 변경한 값은 다음 복원 기준으로 사용한다.
		original=$current
		expected=$current
		written=0
	fi

	[ "$1" = "$expected" ] && return 0

	expected=$1
	written=1
	settings --user "$android_user" put secure "$setting" "$1" 2>/dev/null ||
		fail '화면 키보드 설정을 변경할 수 없습니다.'
}

restore_keyboard() {
	[ "$written" = 1 ] && [ "$expected" != "$original" ] || return 0

	current=$(read_setting) && valid_setting "$current" || return 1
	[ "$current" = "$expected" ] || return 0

	if [ "$original" = null ]; then
		settings --user "$android_user" delete secure "$setting" 2>/dev/null
	else
		settings --user "$android_user" put secure "$setting" "$original" 2>/dev/null
	fi
}

cleanup() {
	status=$1
	trap - EXIT
	trap '' HUP INT TERM

	if ! restore_keyboard; then
		printf '%s\n' '화면 키보드 설정을 복원할 수 없습니다.' >&2
		status=1
	fi

	for monitor in $monitor_pids; do
		kill "$monitor" 2>/dev/null
	done

	if [ -n "$producer_pid" ]; then
		kill "$producer_pid" 2>/dev/null
		wait "$producer_pid" 2>/dev/null
	fi

	if ! rmdir "$session" 2>/dev/null; then
		printf '%s\n' '화면 키보드 세션의 임시 폴더를 정리할 수 없습니다.' >&2
		status=1
	fi

	exit "$status"
}

relay_pc_commands() {
	while IFS= read -r command; do
		case "$command" in
			pc) printf 'pc\n' ;;
			stop) break ;;
		esac
	done
	printf 'stop\n'
}

stop_panel_watch() {
	trap - EXIT
	trap '' HUP INT TERM

	[ -z "$event_pid" ] || kill "$event_pid" 2>/dev/null
	[ -z "$filter_pid" ] || kill "$filter_pid" 2>/dev/null
	[ -z "$event_pid" ] || wait "$event_pid" 2>/dev/null
	[ -z "$filter_pid" ] || wait "$filter_pid" 2>/dev/null
}

watch_panel() {
	event_pid=
	filter_pid=
	start_interrupted=0
	trap stop_panel_watch EXIT
	trap 'start_interrupted=1' HUP INT TERM

	# exec로 보조 셸을 실제 감시 명령으로 교체해 종료할 PID를 추적한다.
	{ exec getevent -l -v2 "$1" </dev/null 2>/dev/null; } |&
	event_pid=$!
	{
		exec awk -v device="$1" '
			$1 == "add" && $2 == "device" && $NF == device { print "ready"; fflush() }
			$1 == "EV_KEY" && $2 == "BTN_TOUCH" && $3 == "DOWN" { print "touch"; fflush() }
		'
	} <&p 2>/dev/null &
	filter_pid=$!

	trap 'exit 1' HUP INT TERM
	[ "$start_interrupted" = 0 ] || exit 1

	print -r -- "monitor_pids $event_pid $filter_pid"
	wait "$filter_pid" 2>/dev/null
	print -r -- monitor_stopped
}

stop_event_sources() {
	trap - EXIT
	trap '' HUP INT TERM

	for child in $event_children; do
		kill "$child" 2>/dev/null
	done

	for child in $event_children; do
		wait "$child" 2>/dev/null
	done
}

produce_events() {
	event_children=
	start_interrupted=0
	trap stop_event_sources EXIT
	trap 'start_interrupted=1' HUP INT TERM

	relay_pc_commands <&4 4<&- &
	event_children=$!
	exec 4<&-

	for panel in $panels; do
		watch_panel "$panel" </dev/null &
		event_children="$event_children $!"
	done

	trap 'exit 1' HUP INT TERM
	[ "$start_interrupted" = 0 ] || exit 1

	# 메인이 종료되면 TERM 또는 익명 제어 파이프의 EOF로 감시도 정리한다.
	IFS= read -r shutdown
}

if ! mkdir "$session" 2>/dev/null; then
	fail '다른 화면 키보드 세션이 실행 중이거나 임시 폴더를 만들 수 없습니다.'
fi
trap 'cleanup "$?"' EXIT
trap 'exit 1' HUP INT TERM

panels=$(getevent -pl </dev/null 2>/dev/null | awk '
	function report() {
		if (device != "" && direct && tracking_id && touch) print device
	}
	$1 == "add" && $2 == "device" {
		report()
		device = ($NF ~ /^\/dev\/input\/event[0-9]+$/) ? $NF : ""
		direct = tracking_id = touch = 0
		next
	}
	/^[[:space:]]*name:/ { next }
	/(^|[[:space:]])INPUT_PROP_DIRECT([[:space:]]|$)/ { direct = 1 }
	/(^|[[:space:]])ABS_MT_TRACKING_ID([[:space:]]|$)/ { tracking_id = 1 }
	/(^|[[:space:]])BTN_TOUCH([[:space:]]|$)/ { touch = 1 }
	END { report(); fflush() }
' 2>/dev/null) || fail '기기의 터치 입력을 분석할 수 없습니다.'
[ -n "$panels" ] || fail '기기에서 직접 터치를 감지할 수 없습니다.'

android_user=$(am get-current-user 2>/dev/null) || fail '현재 Android 사용자를 확인할 수 없습니다.'
case "$android_user" in
	''|*[!0-9]*) fail '현재 Android 사용자를 확인할 수 없습니다.' ;;
esac

original=$(read_setting) && valid_setting "$original" ||
	fail '화면 키보드 설정을 읽을 수 없습니다.'
expected=$original

# 비동기 감시의 stdin과 ADB stdin을 분리하고, 감시 출력은 화면 제어 신호로 제한한다.
exec 4<&0
start_interrupted=0
trap 'start_interrupted=1' HUP INT TERM
produce_events |&
producer_pid=$!
trap 'exit 1' HUP INT TERM
exec 4<&-
[ "$start_interrupted" = 0 ] || exit 1

pending=0
for panel in $panels; do
	pending=$((pending + 1))
done

deadline=$((SECONDS + 5))
pending_pids=$pending
started=0

while :; do
	if [ "$started" = 0 ]; then
		remaining=$((deadline - SECONDS))
		[ "$remaining" -gt 0 ] && IFS=' ' read -r -t "$remaining" -p event source_pid filter_pid ||
			fail '터치 감시를 시작하지 못했습니다.'
	else
		IFS=' ' read -r -p event source_pid filter_pid ||
			fail '화면 키보드 제어 채널이 종료되었습니다.'
	fi

	case "$event" in
		ready) pending=$((pending - 1)) ;;
		monitor_pids)
			[ "$source_pid" -gt 1 ] 2>/dev/null && [ "$filter_pid" -gt 1 ] 2>/dev/null ||
				fail '터치 감시 프로세스를 확인할 수 없습니다.'
			monitor_pids="$monitor_pids $source_pid $filter_pid"
			pending_pids=$((pending_pids - 1))
			;;
		pc)
			[ "$started" = 1 ] && set_keyboard 0
			;;
		touch)
			[ "$started" = 1 ] && set_keyboard 1
			;;
		stop) exit 0 ;;
		monitor_stopped) fail '터치 감시가 종료되었습니다.' ;;
	esac

	if [ "$started" = 0 ] && [ "$pending" = 0 ] && [ "$pending_pids" = 0 ]; then
		set_keyboard 0
		started=1
	fi
done
